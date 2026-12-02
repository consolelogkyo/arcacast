//! Webcam via Media Foundation (Source Reader) -> textura BGRA na GPU.
//!
//! Entrega `CapturedFrame` no mesmo formato da captura de tela, então o resto do pipeline
//! (NV12 na GPU -> encoder de hardware -> rede) não muda. A leitura roda numa thread própria
//! porque `ReadSample` bloqueia até a câmera entregar o próximo quadro.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use windows::core::{HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};

use super::d3d::D3D;
use super::wgc::CapturedFrame;
use crate::com::ComGuard;

/// Problema conhecido ao usar a câmera, com um texto que a pessoa entende e um código estável para a
/// interface (ela mostra o aviso e, na privacidade, um botão para abrir as configurações do Windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraProblem {
    /// O Windows bloqueia a câmera (Privacidade e segurança > Câmera).
    Privacy,
    /// Outro app está com a câmera, ou o Windows não conseguiu ligá-la agora.
    Busy,
}

impl CameraProblem {
    pub fn code(self) -> &'static str {
        match self {
            CameraProblem::Privacy => "camera_privacy",
            CameraProblem::Busy => "camera_busy",
        }
    }

    /// Procura o problema da câmera na cadeia de um erro.
    pub fn find(e: &anyhow::Error) -> Option<Self> {
        e.chain().find_map(|c| c.downcast_ref::<CameraProblem>().copied())
    }
}

impl std::fmt::Display for CameraProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CameraProblem::Privacy => {
                "O Windows está bloqueando a câmera. Libere em Configurações > Privacidade e segurança > Câmera \
                 (\"Acesso à câmera\" e \"Permitir que aplicativos da área de trabalho acessem a câmera\")."
            }
            CameraProblem::Busy => {
                "A câmera não ligou: outro app (Discord, Teams, navegador, app Câmera) pode estar usando ela. \
                 Feche o outro app; a transmissão tenta de novo sozinha."
            }
        })
    }
}

impl std::error::Error for CameraProblem {}

/// `MF_E_HW_MFT_FAILED_START_STREAMING`: visto em uso real (log de 2026-12-02) com a câmera tomada por
/// outro app ou bloqueada na privacidade do Windows.
const MF_E_HW_MFT_FAILED_START_STREAMING: HRESULT = HRESULT(0xC00D3704u32 as i32);
/// `MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED` / `_PREEMPTED`: outro app tomou a câmera.
const MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED: HRESULT = HRESULT(0xC00D3EA2u32 as i32);
const MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED: HRESULT = HRESULT(0xC00D3EA3u32 as i32);

/// A privacidade do Windows nega a câmera (geral, para apps da área de trabalho ou por política da máquina).
/// O Windows não devolve um código próprio para isso: o mesmo erro aparece com a câmera em uso por outro app.
fn camera_denied_by_privacy() -> bool {
    const BASE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";
    let keys: [(HKEY, String); 3] = [
        (HKEY_CURRENT_USER, BASE.to_string()),
        (HKEY_CURRENT_USER, format!(r"{BASE}\NonPackaged")),
        (HKEY_LOCAL_MACHINE, BASE.to_string()),
    ];
    keys.iter().any(|(root, path)| registry_string(*root, path, "Value").is_some_and(|v| v.eq_ignore_ascii_case("Deny")))
}

fn registry_string(root: HKEY, path: &str, name: &str) -> Option<String> {
    let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let mut buf = [0u16; 64];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            root,
            PCWSTR(path.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut len),
        )
    };
    if r.is_err() {
        return None;
    }
    let n = (len as usize / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]).trim_end_matches('\0').to_string())
}

/// Traduz o erro do Windows ao abrir/ler a câmera para um aviso que a pessoa entende.
fn camera_error(e: &windows::core::Error, context: &str) -> anyhow::Error {
    let code = e.code();
    if code == E_ACCESSDENIED || camera_denied_by_privacy() {
        return CameraProblem::Privacy.into();
    }
    if [MF_E_HW_MFT_FAILED_START_STREAMING, MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED, MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED]
        .contains(&code)
    {
        return CameraProblem::Busy.into();
    }
    anyhow!("{context}: {e}")
}

/// Uma câmera de vídeo conectada.
#[derive(Debug, Clone)]
pub struct CameraInfo {
    /// Link simbólico do dispositivo (identificador estável enquanto ela estiver conectada).
    pub id: String,
    pub name: String,
}

fn mf_startup() -> Result<()> {
    static STARTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *STARTED.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).is_ok() }) {
        Ok(())
    } else {
        bail!("MFStartup falhou")
    }
}

unsafe fn alloc_string(a: &IMFActivate, key: &windows::core::GUID) -> Option<String> {
    let mut p = PWSTR::null();
    let mut len = 0u32;
    a.GetAllocatedString(key, &mut p, &mut len).ok()?;
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

unsafe fn video_devices() -> Result<Vec<IMFActivate>> {
    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 1)?;
    let attrs = attrs.ok_or_else(|| anyhow!("MFCreateAttributes"))?;
    attrs.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
    let mut ptr: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    MFEnumDeviceSources(&attrs, &mut ptr, &mut count)?;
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

/// Câmeras disponíveis (webcams, placas de captura, câmeras virtuais).
pub fn list_cameras() -> Result<Vec<CameraInfo>> {
    let _com = ComGuard::mta();
    mf_startup()?;
    unsafe {
        Ok(video_devices()?
            .iter()
            .filter_map(|a| {
                Some(CameraInfo {
                    id: alloc_string(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)?,
                    name: alloc_string(a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_else(|| "Câmera".into()),
                })
            })
            .collect())
    }
}

/// Quadro BGRA em memória, linhas contíguas (largura * 4 bytes).
struct RawFrame {
    data: Vec<u8>,
    width: u32,
    height: u32,
}

pub struct CameraCapture {
    d3d: D3D,
    rx: Receiver<Result<RawFrame>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    texture: Option<(ID3D11Texture2D, u32, u32)>,
}

impl CameraCapture {
    /// Abre a câmera `id` (link simbólico) na maior resolução até 1080p e no maior fps até 60.
    pub fn start(d3d: &D3D, id: &str) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<Result<RawFrame>>(2);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<()>>(1);
        let stop = Arc::new(AtomicBool::new(false));
        let (stop2, id) = (stop.clone(), id.to_string());
        let thread = std::thread::Builder::new().name("arca-camera".into()).spawn(move || {
            let _com = ComGuard::mta();
            let reader = match unsafe { open_reader(&id) } {
                Ok(r) => {
                    let _ = ready_tx.send(Ok(()));
                    r
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            read_loop(&reader, &tx, &stop2);
        })?;
        ready_rx.recv_timeout(Duration::from_secs(8)).context("a câmera não respondeu")??;
        Ok(Self { d3d: d3d.clone(), rx, stop, thread: Some(thread), texture: None })
    }

    /// Espera até `timeout` por um quadro novo (descarta os antigos).
    pub fn next_frame(&mut self, timeout: Duration) -> Result<Option<CapturedFrame>> {
        let mut latest = match self.rx.recv_timeout(timeout) {
            Ok(f) => f?,
            Err(mpsc::RecvTimeoutError::Timeout) => return Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => bail!("a câmera foi desconectada"),
        };
        while let Ok(f) = self.rx.try_recv() {
            latest = f?;
        }
        let tex = self.upload(&latest)?;
        Ok(Some(CapturedFrame::from_texture(tex, latest.width, latest.height)))
    }

    fn upload(&mut self, f: &RawFrame) -> Result<ID3D11Texture2D> {
        if !matches!(&self.texture, Some((_, w, h)) if *w == f.width && *h == f.height) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: f.width,
                Height: f.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut t = None;
            unsafe { self.d3d.device.CreateTexture2D(&desc, None, Some(&mut t))? };
            self.texture = Some((t.ok_or_else(|| anyhow!("textura da câmera"))?, f.width, f.height));
        }
        let (tex, _, _) = self.texture.as_ref().unwrap();
        unsafe {
            self.d3d.context.UpdateSubresource(tex, 0, None, f.data.as_ptr() as *const _, f.width * 4, 0);
        }
        Ok(tex.clone())
    }
}

impl Drop for CameraCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn unpack(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

const FIRST_VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

unsafe fn open_reader(id: &str) -> Result<IMFSourceReader> {
    mf_startup()?;
    let device = video_devices()?
        .into_iter()
        .find(|a| alloc_string(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK).as_deref() == Some(id))
        .ok_or_else(|| anyhow!("a câmera foi desconectada"))?;
    let source: IMFMediaSource =
        device.ActivateObject().map_err(|e| camera_error(&e, "não foi possível abrir a câmera (ela está em uso por outro app?)"))?;

    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 1)?;
    let attrs = attrs.ok_or_else(|| anyhow!("MFCreateAttributes"))?;
    // Deixa o Source Reader decodificar MJPG/YUY2/NV12 e converter para RGB32.
    attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
    let reader = MFCreateSourceReaderFromMediaSource(&source, &attrs).context("abrindo leitor da câmera")?;

    // Escolhe o modo nativo: maior resolução até 1080p, depois o maior fps até 60.
    let mut best: Option<(IMFMediaType, (u64, u32))> = None;
    let mut i = 0;
    while let Ok(t) = reader.GetNativeMediaType(FIRST_VIDEO, i) {
        i += 1;
        let (w, h) = unpack(t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0));
        let (num, den) = unpack(t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0));
        if w == 0 || h == 0 || h > 1080 {
            continue;
        }
        let fps = if den > 0 { num / den } else { 0 }.min(60);
        let score = (w as u64 * h as u64, fps);
        if best.as_ref().is_none_or(|(_, s)| score > *s) {
            best = Some((t, score));
        }
    }
    if let Some((t, _)) = &best {
        reader.SetCurrentMediaType(FIRST_VIDEO, None, t).context("modo da câmera")?;
    }

    let out = MFCreateMediaType()?;
    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
    reader.SetCurrentMediaType(FIRST_VIDEO, None, &out).context("a câmera não converte para RGB32")?;
    Ok(reader)
}

fn read_loop(reader: &IMFSourceReader, tx: &SyncSender<Result<RawFrame>>, stop: &AtomicBool) {
    let (mut w, mut h) = current_size(reader);
    while !stop.load(Ordering::Relaxed) {
        let mut flags = 0u32;
        let mut sample: Option<IMFSample> = None;
        let r = unsafe { reader.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample)) };
        if let Err(e) = r {
            let _ = tx.send(Err(camera_error(&e, "a câmera parou de responder")));
            return;
        }
        if flags & (MF_SOURCE_READERF_ERROR.0 as u32 | MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            let _ = tx.send(Err(anyhow!("a câmera foi desconectada")));
            return;
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            (w, h) = current_size(reader);
        }
        let Some(sample) = sample else { continue };
        if w == 0 || h == 0 {
            continue;
        }
        match unsafe { copy_bgra(&sample, w, h) } {
            Ok(data) => match tx.try_send(Ok(RawFrame { data, width: w, height: h })) {
                Ok(()) | Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => return,
            },
            Err(e) => tracing::debug!("quadro da câmera descartado: {e:#}"),
        }
    }
}

fn current_size(reader: &IMFSourceReader) -> (u32, u32) {
    unsafe {
        reader
            .GetCurrentMediaType(FIRST_VIDEO)
            .and_then(|t| t.GetUINT64(&MF_MT_FRAME_SIZE))
            .map(unpack)
            .unwrap_or((0, 0))
    }
}

/// Copia o quadro RGB32 para linhas contíguas de cima para baixo (o RGB do MF pode vir invertido).
unsafe fn copy_bgra(sample: &IMFSample, w: u32, h: u32) -> Result<Vec<u8>> {
    let row = w as usize * 4;
    let mut out = vec![0u8; row * h as usize];
    let buffer = sample.ConvertToContiguousBuffer()?;
    if let Ok(b2) = windows::core::Interface::cast::<IMF2DBuffer>(&buffer) {
        let mut scan0 = std::ptr::null_mut();
        let mut pitch = 0i32;
        b2.Lock2D(&mut scan0, &mut pitch)?;
        for y in 0..h as isize {
            let src = scan0.offset(y * pitch as isize);
            std::ptr::copy_nonoverlapping(src, out.as_mut_ptr().add(y as usize * row), row);
        }
        b2.Unlock2D()?;
    } else {
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        buffer.Lock(&mut ptr, None, Some(&mut len))?;
        let n = out.len().min(len as usize);
        std::ptr::copy_nonoverlapping(ptr, out.as_mut_ptr(), n);
        buffer.Unlock()?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_errors_become_known_problems() {
        // Câmera tomada por outro app (código visto no log real): aviso de "em uso", a não ser que a
        // privacidade desta máquina negue a câmera.
        let busy = camera_error(&windows::core::Error::from(MF_E_HW_MFT_FAILED_START_STREAMING), "x");
        let expected = if camera_denied_by_privacy() { CameraProblem::Privacy } else { CameraProblem::Busy };
        assert_eq!(CameraProblem::find(&busy), Some(expected));
        // Continua achável depois de ganhar contexto pelo caminho.
        let wrapped = busy.context("vídeo");
        assert_eq!(CameraProblem::find(&wrapped), Some(expected));
        assert_eq!(CameraProblem::find(&camera_error(&windows::core::Error::from(E_ACCESSDENIED), "x")), Some(CameraProblem::Privacy));
        // Erro desconhecido mantém o texto do Windows.
        let other = camera_error(&windows::core::Error::from(HRESULT(0x80004005u32 as i32)), "a câmera parou de responder");
        assert_eq!(CameraProblem::find(&other), None);
        assert!(other.to_string().starts_with("a câmera parou de responder"));
    }

    #[test]
    fn reads_camera_privacy_from_registry() {
        // Lê um texto que existe em todo Windows (o número do build), sem depender da câmera nem da
        // privacidade desta máquina: a chave `ConsentStore\webcam` pode não existir (Windows Server, CI).
        let build = registry_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuild");
        assert!(build.as_deref().is_some_and(|b| b.parse::<u32>().is_ok()), "{build:?}");
        assert_eq!(registry_string(HKEY_CURRENT_USER, r"Software\ArcaCastNaoExiste", "Value"), None);
        // Sem a chave, ou com qualquer valor, só não pode travar.
        let _ = camera_denied_by_privacy();
    }
}
