//! Encoder de vídeo via Media Foundation (MFT assíncrono de hardware + fallback de software H.264).
//!
//! Mantém a sequência exata validada em hardware (AMD AMF, NVIDIA NVENC, Intel QuickSync):
//! desbloqueio assíncrono `MF_TRANSFORM_ASYNC_UNLOCK`, configuração de `ICodecAPI` antes dos MediaTypes
//! (`LowDelayVBR` prioritário com fallback automático caso o driver não suporte) e fallback de software H.264.

use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use windows::core::{Interface, GUID, PWSTR};
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

impl VideoCodec {
    fn subtype(self) -> GUID {
        match self {
            VideoCodec::H264 => MFVideoFormat_H264,
            VideoCodec::Hevc => MFVideoFormat_HEVC,
            VideoCodec::Av1 => MFVideoFormat_AV1,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            VideoCodec::H264 => "H.264",
            VideoCodec::Hevc => "HEVC",
            VideoCodec::Av1 => "AV1",
        }
    }
}

#[derive(Debug, Clone)]
pub struct EncoderInfo {
    pub codec: VideoCodec,
    pub name: String,
    pub adapter_luid: Option<(u32, i32)>,
    pub hardware: bool,
}

#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
    /// Configuração conservadora para GPUs/drivers antigos: sem modo de baixa latência e com bitrate
    /// constante (alguns encoders antigos travam ou entregam só os primeiros quadros com LowDelayVBR).
    pub compat: bool,
    /// Modo de baixa latência (`MF_LOW_LATENCY` + `AVLowLatencyMode`). Em alguns encoders (visto na AMD)
    /// ele deixa só 1 quadro em voo; com a placa baixando o clock do encoder, cada quadro passa a levar
    /// ~27 ms e a transmissão cai para ~26 fps. Sem ele o encoder aceita 3 quadros e fica mais rápido.
    /// Ignorado com `compat` (que já desliga).
    pub low_latency: bool,
}

/// Um access unit codificado (Annex B para H.264/HEVC, OBUs para AV1).
#[derive(Debug, Clone)]
pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub keyframe: bool,
    pub pts_100ns: i64,
    pub encode_latency: Duration,
}

fn startup() -> Result<()> {
    static STARTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let ok = *STARTED.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok() });
    if !ok {
        bail!("MFStartup falhou");
    }
    Ok(())
}

unsafe fn enum_activates(codec: VideoCodec, hardware: bool) -> Result<Vec<IMFActivate>> {
    let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
    let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: codec.subtype() };
    let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    let flags = if hardware {
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER
    } else {
        MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER
    };
    MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, Some(&input), Some(&output), &mut ptr, &mut count)?;
    let mut out = Vec::new();
    if !ptr.is_null() {
        for item in std::slice::from_raw_parts_mut(ptr, count as usize) {
            if let Some(a) = item.take() {
                out.push(a);
            }
        }
        CoTaskMemFree(Some(ptr as *const _));
    }
    Ok(out)
}

unsafe fn activate_info(a: &IMFActivate, codec: VideoCodec, hardware: bool) -> EncoderInfo {
    let mut name = PWSTR::null();
    let mut len = 0u32;
    let name = if a.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut name, &mut len).is_ok() {
        let s = name.to_string().unwrap_or_default();
        CoTaskMemFree(Some(name.0 as *const _));
        s
    } else {
        "desconhecido".into()
    };
    let mut luid = [0u8; 8];
    let mut got = 0u32;
    let adapter_luid = a
        .GetBlob(&MFT_ENUM_ADAPTER_LUID, &mut luid, Some(&mut got))
        .ok()
        .filter(|_| got == 8)
        .map(|_| (u32::from_le_bytes(luid[0..4].try_into().unwrap()), i32::from_le_bytes(luid[4..8].try_into().unwrap())));
    EncoderInfo { codec, name, adapter_luid, hardware }
}

pub fn list_encoders() -> Result<Vec<EncoderInfo>> {
    startup()?;
    let mut out = Vec::new();
    for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1] {
        unsafe {
            for a in enum_activates(codec, true)? {
                out.push(activate_info(&a, codec, true));
            }
        }
    }
    if !out.iter().any(|e| e.codec == VideoCodec::H264) {
        unsafe {
            for a in enum_activates(VideoCodec::H264, false)? {
                out.push(activate_info(&a, VideoCodec::H264, false));
            }
        }
    }
    Ok(out)
}

struct SendPtr<T>(T);
unsafe impl<T> Send for SendPtr<T> {}
unsafe impl<T> Sync for SendPtr<T> {}

struct Shared {
    transform: SendPtr<IMFTransform>,
    codec: VideoCodec,
    need_input: AtomicU32,
    stopped: AtomicBool,
    submitted: Mutex<HashMap<i64, Instant>>,
    seq_header: Mutex<Vec<u8>>,
}

struct SyncFallback {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    provides_samples: bool,
    out_size: u32,
    output_tx: mpsc::Sender<Result<EncodedFrame>>,
}

pub struct HwEncoder {
    shared: Arc<Shared>,
    codec_api: Option<SendPtr<ICodecAPI>>,
    _device_manager: Option<IMFDXGIDeviceManager>,
    events_thread: Option<JoinHandle<()>>,
    sync_fallback: Option<SyncFallback>,
    output_rx: mpsc::Receiver<Result<EncodedFrame>>,
    frame_duration: i64,
    force_key: bool,
    pub info: EncoderInfo,
    pub config: EncoderConfig,
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

impl HwEncoder {
    pub fn new(device: &ID3D11Device, adapter_luid: LUID, config: EncoderConfig) -> Result<Self> {
        Self::open(device, adapter_luid, config, true)
    }

    /// Só o encoder H.264 de software do Windows (último recurso quando o de hardware trava repetidamente).
    pub fn new_software(device: &ID3D11Device, adapter_luid: LUID, mut config: EncoderConfig) -> Result<Self> {
        config.codec = VideoCodec::H264;
        Self::open(device, adapter_luid, config, false)
    }

    fn open(device: &ID3D11Device, adapter_luid: LUID, config: EncoderConfig, allow_hw: bool) -> Result<Self> {
        startup()?;
        unsafe {
            let want = (adapter_luid.LowPart, adapter_luid.HighPart);
            let hw_list = if allow_hw { enum_activates(config.codec, true).unwrap_or_default() } else { Vec::new() };
            let mut candidates: Vec<(IMFActivate, bool)> = Vec::new();
            for a in &hw_list {
                if activate_info(a, config.codec, true).adapter_luid == Some(want) {
                    candidates.push((a.clone(), true));
                }
            }
            for a in hw_list {
                if activate_info(&a, config.codec, true).adapter_luid != Some(want) {
                    candidates.push((a, true));
                }
            }
            if config.codec == VideoCodec::H264 {
                if let Ok(sw_list) = enum_activates(VideoCodec::H264, false) {
                    for a in sw_list {
                        candidates.push((a, false));
                    }
                }
            }

            let mut last_err = None;
            for (chosen, is_hw) in candidates {
                match Self::try_open(device, &chosen, is_hw, config.clone()) {
                    Ok(enc) => return Ok(enc),
                    Err(e) => {
                        tracing::warn!("encoder candidato recusou configuração: {e:#}");
                        last_err = Some(e);
                    }
                }
            }
            Err(last_err.unwrap_or_else(|| anyhow!("nenhum encoder {} disponível neste PC", config.codec.name())))
        }
    }

    unsafe fn try_open(device: &ID3D11Device, chosen: &IMFActivate, is_hw: bool, config: EncoderConfig) -> Result<Self> {
        let info = activate_info(chosen, config.codec, is_hw);
        let transform: IMFTransform = chosen.ActivateObject().context("ActivateObject")?;

        // Todo encoder de hardware MFT no Windows é assíncrono por especificação WHQL e exige UNLOCK explícito!
        let is_async = if is_hw {
            let attrs = transform.GetAttributes()?;
            attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            if config.low_latency && !config.compat {
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            true
        } else if let Ok(attrs) = transform.GetAttributes() {
            let a = attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0;
            if a {
                let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
            }
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            a
        } else {
            false
        };

        let mut device_manager = None;
        if is_hw {
            let mut reset_token = 0u32;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut manager)?;
            let manager = manager.unwrap();
            manager.ResetDevice(device, reset_token)?;
            transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize).context("SET_D3D_MANAGER")?;
            device_manager = Some(manager);
        }

        // IMPORTANTE: Configura ICodecAPI ANTES de SetOutputType/SetInputType (reaplicar depois trava o fila do AMD AMF!).
        let codec_api = transform.cast::<ICodecAPI>().ok();
        if let Some(api) = &codec_api {
            apply_codec_api(api, &config);
        }

        let out_type = MFCreateMediaType()?;
        out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        out_type.SetGUID(&MF_MT_SUBTYPE, &config.codec.subtype())?;
        out_type.SetUINT32(&MF_MT_AVG_BITRATE, config.bitrate_bps)?;
        out_type.SetUINT64(&MF_MT_FRAME_SIZE, pack(config.width, config.height))?;
        out_type.SetUINT64(&MF_MT_FRAME_RATE, pack(config.fps, 1))?;
        out_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        if config.codec == VideoCodec::H264 {
            let profile = if is_hw { eAVEncH264VProfile_High.0 as u32 } else { eAVEncH264VProfile_Base.0 as u32 };
            let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, profile);
        }
        transform.SetOutputType(0, &out_type, 0).context("SetOutputType")?;

        let in_type = MFCreateMediaType()?;
        in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack(config.width, config.height))?;
        in_type.SetUINT64(&MF_MT_FRAME_RATE, pack(config.fps, 1))?;
        in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        let _ = in_type.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
        let _ = in_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
        transform.SetInputType(0, &in_type, 0).context("SetInputType")?;

        let seq_header = read_sequence_header(&transform);
        let stream_info = transform.GetOutputStreamInfo(0)?;
        let provides_samples = stream_info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
        let out_size = stream_info.cbSize.max(config.width * config.height);

        transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;

        let shared = Arc::new(Shared {
            transform: SendPtr(transform.clone()),
            codec: config.codec,
            need_input: AtomicU32::new(if is_async { 0 } else { 1 }),
            stopped: AtomicBool::new(false),
            submitted: Mutex::new(HashMap::new()),
            seq_header: Mutex::new(seq_header),
        });
        let (tx, rx) = mpsc::channel();

        let (events_thread, sync_fallback) = if is_async {
            let events: IMFMediaEventGenerator = transform.cast()?;
            let sh = shared.clone();
            let ev = SendPtr(events);
            let t = std::thread::Builder::new().name("arca-encoder-events".into()).spawn(move || {
                let ev = ev;
                event_loop(&sh, &ev.0, provides_samples, out_size, &tx);
            })?;
            (Some(t), None)
        } else {
            let context = device.GetImmediateContext()?;
            (
                None,
                Some(SyncFallback {
                    device: device.clone(),
                    context,
                    staging: None,
                    provides_samples,
                    out_size,
                    output_tx: tx,
                }),
            )
        };

        Ok(Self {
            shared,
            codec_api: codec_api.map(SendPtr),
            _device_manager: device_manager,
            events_thread,
            sync_fallback,
            output_rx: rx,
            frame_duration: 10_000_000 / config.fps.max(1) as i64,
            force_key: true,
            info,
            config,
        })
    }

    pub fn can_accept(&self) -> bool {
        self.sync_fallback.is_some() || self.shared.need_input.load(Ordering::Acquire) > 0
    }

    pub fn request_keyframe(&mut self) {
        self.force_key = true;
    }

    pub fn set_bitrate(&mut self, bps: u32) {
        if let Some(api) = &self.codec_api {
            unsafe {
                let _ = api.0.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bps));
            }
        }
        self.config.bitrate_bps = bps;
    }

    pub fn encode(&mut self, nv12: &ID3D11Texture2D, pts_100ns: i64) -> Result<()> {
        unsafe {
            if self.force_key {
                if let Some(api) = &self.codec_api {
                    let _ = api.0.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
                }
                self.force_key = false;
            }

            {
                let mut sub = self.shared.submitted.lock().unwrap();
                if sub.len() > 64 {
                    sub.retain(|_, t| t.elapsed() < Duration::from_secs(2));
                }
                sub.insert(pts_100ns, Instant::now());
            }

            if let Some(sw) = &mut self.sync_fallback {
                let sample = nv12_to_cpu_sample(&sw.device, &sw.context, &mut sw.staging, nv12, pts_100ns, self.frame_duration)?;
                self.shared.transform.0.ProcessInput(0, &sample, 0).context("ProcessInput (SW)")?;
                while let Some(f) = pull_output(&self.shared, sw.provides_samples, sw.out_size)? {
                    let _ = sw.output_tx.send(Ok(f));
                }
                return Ok(());
            }

            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12, 0, false)?;
            if let Ok(b2) = buffer.cast::<IMF2DBuffer>() {
                if let Ok(len) = b2.GetContiguousLength() {
                    buffer.SetCurrentLength(len)?;
                }
            }
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts_100ns)?;
            sample.SetSampleDuration(self.frame_duration)?;
            self.shared.need_input.fetch_sub(1, Ordering::AcqRel);
            self.shared.transform.0.ProcessInput(0, &sample, 0).context("ProcessInput")?;
        }
        Ok(())
    }

    pub fn try_recv(&self) -> Option<Result<EncodedFrame>> {
        self.output_rx.try_recv().ok()
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Option<Result<EncodedFrame>> {
        self.output_rx.recv_timeout(timeout).ok()
    }
}

/// Quanto esperar o driver encerrar o encoder antes de seguir sem ele.
const TEARDOWN_WAIT: Duration = Duration::from_millis(1500);

impl Drop for HwEncoder {
    /// Encerra o encoder fora da thread de vídeo. Alguns drivers (visto na AMD RX 9070 XT, ao recriar o
    /// encoder durante a transmissão) às vezes nunca voltam do encerramento: a thread de vídeo ficava
    /// presa para sempre e a transmissão parava sem erro. Agora, se passar do prazo, ela segue.
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        let parts = SendPtr((self.shared.clone(), self.codec_api.take(), self._device_manager.take(), self.events_thread.take()));
        let (done_tx, done_rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("arca-encoder-drop".into()).spawn(move || {
            let parts = parts;
            let SendPtr((shared, codec_api, manager, events)) = parts;
            let t0 = Instant::now();
            unsafe {
                if let Ok(sd) = shared.transform.0.cast::<IMFShutdown>() {
                    let _ = sd.Shutdown();
                }
            }
            tracing::debug!("encoder: Shutdown em {:?}", t0.elapsed());
            if let Some(t) = events {
                let _ = t.join();
            }
            tracing::debug!("encoder: eventos encerrados em {:?}", t0.elapsed());
            drop((codec_api, manager, shared));
            tracing::debug!("encoder: liberado em {:?}", t0.elapsed());
            let _ = done_tx.send(());
        });
        if spawned.is_ok() && done_rx.recv_timeout(TEARDOWN_WAIT).is_err() {
            tracing::warn!("o driver de vídeo não encerrou o encoder a tempo; seguindo sem esperar");
        }
    }
}

unsafe fn apply_codec_api(api: &ICodecAPI, config: &EncoderConfig) {
    if config.compat {
        let _ = api.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32));
        let _ = api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(config.bitrate_bps));
        let _ = api.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
        let _ = api.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(config.fps.max(1) * 2));
        return;
    }
    if config.low_latency {
        let _ = api.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
    }

    // Tenta LowDelayVBR (ideal em AMD/Intel). Só cai para outros modos se o driver rejeitar LowDelayVBR!
    if api
        .SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(eAVEncCommonRateControlMode_LowDelayVBR.0 as u32))
        .is_err()
    {
        if api
            .SetValue(
                &CODECAPI_AVEncCommonRateControlMode,
                &VARIANT::from(eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32),
            )
            .is_ok()
        {
            let _ = api.SetValue(&CODECAPI_AVEncCommonMaxBitRate, &VARIANT::from(config.bitrate_bps.saturating_mul(5) / 4));
        } else {
            let _ = api.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32));
        }
    }

    let _ = api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(config.bitrate_bps));
    let vbv = ((config.bitrate_bps as u64 * 3 / 2) / config.fps.max(1) as u64) as u32;
    let _ = api.SetValue(&CODECAPI_AVEncCommonBufferSize, &VARIANT::from(vbv));
    let _ = api.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
    let _ = api.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(config.fps.max(1) * 3));
}

unsafe fn read_sequence_header(transform: &IMFTransform) -> Vec<u8> {
    let Ok(mt) = transform.GetOutputCurrentType(0) else { return Vec::new() };
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    if mt.GetAllocatedBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut ptr, &mut len).is_ok() && !ptr.is_null() && len > 0 {
        let v = std::slice::from_raw_parts(ptr, len as usize).to_vec();
        CoTaskMemFree(Some(ptr as *const _));
        v
    } else {
        Vec::new()
    }
}

unsafe fn nv12_to_cpu_sample(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    staging: &mut Option<(ID3D11Texture2D, u32, u32)>,
    nv12: &ID3D11Texture2D,
    pts_100ns: i64,
    duration: i64,
) -> Result<IMFSample> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    nv12.GetDesc(&mut desc);
    if !matches!(staging, Some((_, w, h)) if *w == desc.Width && *h == desc.Height) {
        let sdesc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..desc
        };
        let mut t = None;
        device.CreateTexture2D(&sdesc, None, Some(&mut t))?;
        *staging = Some((t.ok_or_else(|| anyhow!("staging NV12"))?, desc.Width, desc.Height));
    }
    let (st, w, h) = staging.as_ref().unwrap();
    let (w, h) = (*w as usize, *h as usize);
    context.CopyResource(st, nv12);
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    context.Map(st, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
    let total = w * h * 3 / 2;
    let buf = MFCreateMemoryBuffer(total as u32)?;
    let mut dst_ptr = std::ptr::null_mut();
    buf.Lock(&mut dst_ptr, None, None)?;
    let pitch = map.RowPitch as usize;
    let src = std::slice::from_raw_parts(map.pData as *const u8, pitch * h * 3 / 2);
    let dst = std::slice::from_raw_parts_mut(dst_ptr, total);
    for y in 0..(h * 3 / 2) {
        dst[y * w..(y + 1) * w].copy_from_slice(&src[y * pitch..y * pitch + w]);
    }
    buf.Unlock()?;
    buf.SetCurrentLength(total as u32)?;
    context.Unmap(st, 0);

    let sample = MFCreateSample()?;
    sample.AddBuffer(&buf)?;
    sample.SetSampleTime(pts_100ns)?;
    sample.SetSampleDuration(duration)?;
    Ok(sample)
}

fn event_loop(
    shared: &Shared,
    events: &IMFMediaEventGenerator,
    provides_samples: bool,
    out_size: u32,
    tx: &mpsc::Sender<Result<EncodedFrame>>,
) {
    loop {
        let ev = match unsafe { events.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0)) } {
            Ok(e) => e,
            Err(e) => {
                if !shared.stopped.load(Ordering::Acquire) {
                    let _ = tx.send(Err(anyhow!("evento do encoder: {e}")));
                }
                return;
            }
        };
        let kind = unsafe { ev.GetType() }.unwrap_or(0) as i32;
        if kind == METransformNeedInput.0 {
            shared.need_input.fetch_add(1, Ordering::AcqRel);
        } else if kind == MEError.0 {
            // O MFT parou por erro interno (driver, TDR...). Sem avisar, a fila ficaria parada em 0 fps.
            let status = unsafe { ev.GetStatus() }.map(|s| s.0).unwrap_or(0);
            if !shared.stopped.load(Ordering::Acquire) {
                let _ = tx.send(Err(anyhow!("o encoder de vídeo reportou erro 0x{status:08X}")));
            }
            return;
        } else if kind == METransformHaveOutput.0 {
            match unsafe { pull_output(shared, provides_samples, out_size) } {
                Ok(Some(f)) => {
                    if tx.send(Ok(f)).is_err() {
                        return;
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        }
    }
}

unsafe fn pull_output(shared: &Shared, provides_samples: bool, out_size: u32) -> Result<Option<EncodedFrame>> {
    let transform = &shared.transform.0;
    let own_sample = if provides_samples {
        None
    } else {
        let s = MFCreateSample()?;
        s.AddBuffer(&MFCreateMemoryBuffer(out_size)?)?;
        Some(s)
    };
    let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
        dwStreamID: 0,
        pSample: ManuallyDrop::new(own_sample),
        dwStatus: 0,
        pEvents: ManuallyDrop::new(None),
    }];
    let mut status = 0u32;
    let r = transform.ProcessOutput(0, &mut buffers, &mut status);
    let [b] = buffers;
    let sample = ManuallyDrop::into_inner(b.pSample);
    drop(ManuallyDrop::into_inner(b.pEvents));
    if let Err(e) = r {
        if e.code() == MF_E_TRANSFORM_STREAM_CHANGE {
            let t = transform.GetOutputAvailableType(0, 0)?;
            transform.SetOutputType(0, &t, 0)?;
            *shared.seq_header.lock().unwrap() = read_sequence_header(transform);
            return Ok(None);
        }
        if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
            return Ok(None);
        }
        return Err(anyhow!("ProcessOutput: {e}"));
    }
    let Some(sample) = sample else { return Ok(None) };
    let pts = sample.GetSampleTime().unwrap_or(0);
    let mut keyframe = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
    let buffer = sample.ConvertToContiguousBuffer()?;
    let mut ptr = std::ptr::null_mut();
    let mut len = 0u32;
    buffer.Lock(&mut ptr, None, Some(&mut len))?;
    let raw = std::slice::from_raw_parts(ptr, len as usize);
    if !keyframe && shared.codec == VideoCodec::H264 && crate::bitstream::h264_is_idr(raw) {
        keyframe = true;
    }
    let data = if keyframe && shared.codec == VideoCodec::H264 && !crate::bitstream::h264_nal_types(raw).contains(&7) {
        let hdr = shared.seq_header.lock().unwrap();
        if !hdr.is_empty() {
            let mut full = Vec::with_capacity(hdr.len() + raw.len());
            full.extend_from_slice(&hdr);
            full.extend_from_slice(raw);
            full
        } else {
            raw.to_vec()
        }
    } else {
        raw.to_vec()
    };
    buffer.Unlock()?;
    let submitted = shared.submitted.lock().unwrap().remove(&pts);
    Ok(Some(EncodedFrame {
        data,
        keyframe,
        pts_100ns: pts,
        encode_latency: submitted.map(|t| t.elapsed()).unwrap_or_default(),
    }))
}
