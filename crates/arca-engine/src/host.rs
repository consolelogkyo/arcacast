//! Sessão de transmissão: captura de tela + áudio por processo -> encoders -> MediaHost.
//!
//! - Prévia instantânea (<20 ms) em 60 FPS: guarda em cache o último keyframe IDR codificado e a
//!   última textura NV12, entregando o quadro imediatamente ao abrir a prévia ou quando um espectador
//!   entra mesmo se a janela compartilhada estiver 100% estática!

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use arca_capture::audio::{AudioMixer, LoopbackMode, ProcessLoopback, SourceBuffer};
use arca_capture::video::{output_size, CameraProblem, CaptureTarget, Nv12Converter, VideoSource, D3D};
use arca_codec::audio::AudioEncoder;
use arca_codec::{EncoderConfig, FramePacer, HwEncoder, VideoCodec};
use arca_net::media::{now_us, MediaHost, VideoPacket, ViewerStats};
use arca_proto::{AudioHeader, AudioInfo, Control, VideoHeader, VideoInfo, LAYER_COUNT, LAYER_ECONOMY, LAYER_MEDIUM, LAYER_ORIGINAL};
use iroh::EndpointId;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

use crate::to_proto;

const ECONOMY_HEIGHT: u32 = 480;
const ECONOMY_KBPS: u32 = 1200;
/// Camada intermediária: primeiro degrau do ABR quando a original pesa para um espectador.
const MEDIUM_HEIGHT: u32 = 720;

/// Bitrate da 720p a partir do bitrate atual da original (~45 %, entre 2 e 4,5 Mbps), nunca acima de
/// 3/4 dela: quando o ABR reduz a original por causa do upload de quem transmite, a 720p desce junto.
fn medium_kbps(original_kbps: u32) -> u32 {
    (original_kbps * 45 / 100).clamp(2000, 4500).min(original_kbps * 3 / 4)
}

/// A 720p só existe com a original acima de 720p e o encoder no modo normal. Nos modos compatível e
/// software (placas antigas, como a RX 550 da v1.0.1) um terceiro encoder em 60 fps pode travar a placa
/// justamente quando a rede de alguém já está ruim; aí o ABR desce direto para a 480p, como antes.
fn medium_possible(original: &Layer) -> bool {
    original.mode == EncoderMode::Auto && original.enc.config.height > MEDIUM_HEIGHT
}
/// O encoder de software roda no processador: acima disso PCs mais antigos engasgam (e o áudio junto).
const SOFTWARE_MAX_HEIGHT: u32 = 720;
const SOFTWARE_MAX_FPS: u32 = 30;
const SOFTWARE_MAX_KBPS: u32 = 2500;

/// Como a camada original é codificada. Sobe um degrau sozinho quando o encoder trava, e o app guarda
/// o modo que funcionou por placa + versão do driver (`HostStats::adapter_key`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EncoderMode {
    /// Hardware com baixa latência (LowDelayVBR). Padrão.
    #[default]
    Auto,
    /// Hardware H.264 conservador (bitrate constante, sem modo de baixa latência): GPUs/drivers antigos.
    Compat,
    /// Encoder H.264 de software do Windows, limitado a 720p30.
    Software,
}

impl EncoderMode {
    pub fn next(self) -> Self {
        match self {
            EncoderMode::Auto => EncoderMode::Compat,
            _ => EncoderMode::Software,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            EncoderMode::Auto => "auto",
            EncoderMode::Compat => "compatível",
            EncoderMode::Software => "software",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(EncoderMode::Auto),
            "compatível" | "compat" => Some(EncoderMode::Compat),
            "software" => Some(EncoderMode::Software),
            _ => None,
        }
    }
}

impl std::fmt::Display for EncoderMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub trait HostPreviewSink: Send + Sync + 'static {
    fn info(&self, info: &VideoInfo);
    fn frame(&self, header: &VideoHeader, data: &[u8]);
}

#[derive(Debug, Clone)]
pub struct AudioSelection {
    pub pid: u32,
    pub name: String,
    pub mode: LoopbackMode,
    pub gain: f32,
}

#[derive(Debug, Clone)]
pub struct VideoSettings {
    pub target: CaptureTarget,
    pub codec: VideoCodec,
    pub max_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub show_cursor: bool,
    /// Modos de encoder que já funcionaram neste PC (chave = `D3D::adapter_key`).
    pub learned_modes: Vec<(String, EncoderMode)>,
}

#[derive(Debug, Clone)]
pub struct HostConfig {
    pub title: String,
    pub video: VideoSettings,
    pub audio: Vec<AudioSelection>,
}

#[derive(Debug, Clone, Default)]
pub struct HostStats {
    pub width: u32,
    pub height: u32,
    pub encoder: String,
    pub fps: f32,
    pub kbps: u32,
    pub target_kbps: u32,
    pub effective_kbps: u32,
    pub abr_active: bool,
    pub encode_ms: f32,
    pub keyframes: u64,
    pub source_fps: f32,
    pub economy_active: bool,
    pub economy_kbps: u32,
    pub medium_active: bool,
    pub medium_kbps: u32,
    pub audio_peaks: Vec<(String, f32)>,
    pub error: Option<String>,
    /// Código estável do erro quando a interface tem um aviso próprio (ex.: `camera_privacy`).
    pub error_kind: Option<&'static str>,
    pub source_paused: bool,
    pub encoder_mode: EncoderMode,
    /// Placa + driver em uso (para o app lembrar o modo de encoder que funcionou).
    pub adapter_key: String,
}

enum VideoCmd {
    Reconfigure(VideoSettings),
}

#[derive(Default)]
struct InfoParts {
    title: String,
    video: [Option<VideoInfo>; LAYER_COUNT],
    audio: Option<AudioInfo>,
}

struct Shared {
    host: MediaHost,
    stop: AtomicBool,
    stats: Mutex<HostStats>,
    bitrate_kbps: AtomicU32,
    last_video: Mutex<VideoSettings>,
    info: Mutex<InfoParts>,
    preview_enabled: AtomicBool,
    preview_sink: Mutex<Option<Arc<dyn HostPreviewSink>>>,
    /// Último keyframe IDR codificado da camada principal (permite prévia instantânea <20 ms!).
    last_idr: Mutex<Option<(VideoHeader, Vec<u8>)>>,
}

impl Shared {
    fn publish_info(&self) {
        let p = self.info.lock().unwrap();
        for layer in [LAYER_ORIGINAL, LAYER_ECONOMY, LAYER_MEDIUM] {
            if let Some(v) = &p.video[layer as usize] {
                self.host.set_info(
                    layer,
                    Control::StreamInfo { video: Some(v.clone()), audio: p.audio.clone(), title: p.title.clone() },
                );
            }
        }
    }
}

struct AudioRig {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    sources: Vec<Arc<SourceBuffer>>,
    _captures: Vec<ProcessLoopback>,
}

impl AudioRig {
    fn start(sel: &[AudioSelection], host: MediaHost) -> Result<Self> {
        let mut sources = Vec::new();
        let mut captures = Vec::new();
        for s in sel {
            let buf = SourceBuffer::new(s.name.clone());
            buf.set_gain(s.gain);
            captures.push(ProcessLoopback::start(s.pid, s.mode, buf.clone()).with_context(|| format!("áudio de {}", s.name))?);
            sources.push(buf);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let thread = if sources.is_empty() {
            None
        } else {
            let (stop2, srcs) = (stop.clone(), sources.clone());
            Some(std::thread::Builder::new().name("arca-audio-enc".into()).spawn(move || {
                if let Err(e) = audio_loop(srcs, &host, &stop2) {
                    tracing::error!("áudio encerrado: {e:#}");
                }
            })?)
        };
        Ok(Self { stop, thread, sources, _captures: captures })
    }
}

impl Drop for AudioRig {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub struct HostSession {
    shared: Arc<Shared>,
    video_thread: Option<JoinHandle<()>>,
    video_tx: Sender<VideoCmd>,
    audio: Mutex<AudioRig>,
    pub host: MediaHost,
}

fn audio_info(sel: &[AudioSelection]) -> Option<AudioInfo> {
    (!sel.is_empty()).then(|| AudioInfo {
        sample_rate: 48_000,
        channels: 2,
        bitrate_kbps: 128,
        sources: sel.iter().map(|a| a.name.clone()).collect(),
    })
}

impl HostSession {
    pub fn start(cfg: HostConfig, host: MediaHost) -> Result<Self> {
        let shared = Arc::new(Shared {
            host: host.clone(),
            stop: AtomicBool::new(false),
            stats: Mutex::new(HostStats::default()),
            bitrate_kbps: AtomicU32::new(cfg.video.bitrate_kbps),
            last_video: Mutex::new(cfg.video.clone()),
            info: Mutex::new(InfoParts { title: cfg.title.clone(), video: [const { None }; LAYER_COUNT], audio: audio_info(&cfg.audio) }),
            // Inicia ativo para que o quadro #0 já seja codificado antes mesmo da UI montar o canvas!
            preview_enabled: AtomicBool::new(true),
            preview_sink: Mutex::new(None),
            last_idr: Mutex::new(None),
        });
        let audio = AudioRig::start(&cfg.audio, host.clone())?;

        let (video_tx, video_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<()>>(1);
        let sh = shared.clone();
        let settings = cfg.video.clone();
        let video_thread = std::thread::Builder::new().name("arca-video".into()).spawn(move || {
            video_thread(sh, settings, video_rx, ready_tx);
        })?;
        ready_rx.recv_timeout(Duration::from_secs(10)).context("timeout iniciando vídeo")??;
        Ok(Self { shared, video_thread: Some(video_thread), video_tx, audio: Mutex::new(audio), host })
    }

    pub fn stats(&self) -> HostStats {
        let mut s = self.shared.stats.lock().unwrap().clone();
        s.audio_peaks = self.audio.lock().unwrap().sources.iter().map(|b| (b.label.clone(), b.peak())).collect();
        s
    }

    pub fn current_video_info(&self) -> Option<VideoInfo> {
        self.shared.info.lock().unwrap().video[0].clone()
    }

    pub fn has_audio(&self) -> bool {
        self.shared.info.lock().unwrap().audio.is_some()
    }

    /// Conecta ou desconecta a prévia local em 60 FPS (entregando o último keyframe na hora!).
    pub fn set_preview(&self, sink: Option<Arc<dyn HostPreviewSink>>) {
        if let Some(s) = &sink {
            if let Some(v) = &self.shared.info.lock().unwrap().video[0] {
                s.info(v);
            }
            if let Some((hdr, data)) = &*self.shared.last_idr.lock().unwrap() {
                s.frame(hdr, data);
            }
            *self.shared.preview_sink.lock().unwrap() = Some(s.clone());
            self.shared.preview_enabled.store(true, Ordering::Release);
            self.host.request_keyframe_immediate(LAYER_ORIGINAL);
        } else {
            self.shared.preview_enabled.store(false, Ordering::Release);
            *self.shared.preview_sink.lock().unwrap() = None;
        }
    }

    pub fn request_preview_keyframe(&self) {
        if let (Some(s), Some((hdr, data))) = (
            self.shared.preview_sink.lock().unwrap().clone(),
            self.shared.last_idr.lock().unwrap().clone(),
        ) {
            s.frame(&hdr, &data);
        }
        self.host.request_keyframe_immediate(LAYER_ORIGINAL);
    }

    pub fn set_bitrate(&self, kbps: u32) {
        self.shared.bitrate_kbps.store(kbps, Ordering::Relaxed);
        self.shared.last_video.lock().unwrap().bitrate_kbps = kbps;
    }

    pub fn set_gain(&self, source: &str, gain: f32) {
        if let Some(s) = self.audio.lock().unwrap().sources.iter().find(|s| s.label == source) {
            s.set_gain(gain);
        }
    }

    pub fn reconfigure_video(&self, v: VideoSettings, title: String) {
        self.shared.bitrate_kbps.store(v.bitrate_kbps, Ordering::Relaxed);
        *self.shared.last_video.lock().unwrap() = v.clone();
        self.shared.info.lock().unwrap().title = title;
        let _ = self.video_tx.send(VideoCmd::Reconfigure(v));
    }

    pub fn fallback_to_h264(&self) -> bool {
        let mut v = self.shared.last_video.lock().unwrap().clone();
        if v.codec == VideoCodec::H264 {
            return false;
        }
        v.codec = VideoCodec::H264;
        *self.shared.last_video.lock().unwrap() = v.clone();
        let _ = self.video_tx.send(VideoCmd::Reconfigure(v));
        true
    }

    pub fn set_audio(&self, sel: Vec<AudioSelection>) -> Result<()> {
        let mut rig = self.audio.lock().unwrap();
        *rig = AudioRig::start(&[], self.host.clone())?;
        *rig = AudioRig::start(&sel, self.host.clone())?;
        self.shared.info.lock().unwrap().audio = audio_info(&sel);
        self.shared.publish_info();
        Ok(())
    }
}

impl Drop for HostSession {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.video_thread.take() {
            let _ = t.join();
        }
        self.host.end("transmissão encerrada");
    }
}

/// Tempo rodando sem erro para a próxima queda voltar a esperar só 2 s antes de tentar de novo.
const HEALTHY_RUN: Duration = Duration::from_secs(30);

fn video_thread(shared: Arc<Shared>, mut settings: VideoSettings, rx: Receiver<VideoCmd>, ready: mpsc::SyncSender<Result<()>>) {
    let mut ready = Some(ready);
    let mut failures = 0u32;
    while !shared.stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        match run_pipeline(&shared, &settings, &rx, &mut ready) {
            Ok(Some(next)) => {
                settings = next;
                failures = 0;
            }
            Ok(None) => return,
            Err(e) => {
                tracing::error!("vídeo: {e:#}");
                if let Some(r) = ready.take() {
                    let _ = r.send(Err(e));
                    return;
                }
                {
                    let mut st = shared.stats.lock().unwrap();
                    st.error = Some(format!("{e:#}"));
                    st.error_kind = CameraProblem::find(&e).map(CameraProblem::code);
                }
                // Antes ficava parado até alguém mudar a fonte. Agora tenta de novo sozinho (com espera
                // crescente): cobre o driver de vídeo reiniciando, a GPU sendo trocada e a janela que
                // voltou a gerar imagem. Mudar a fonte continua funcionando na hora.
                // Só conta como falha seguida se a transmissão caiu logo depois de voltar. Antes a contagem
                // nunca zerava: depois de 4 quedas espaçadas (horas de live), cada uma deixava a tela
                // parada 10 s em vez de 2 s.
                if started.elapsed() >= HEALTHY_RUN {
                    failures = 0;
                }
                failures += 1;
                let wait = Duration::from_secs((1u64 << failures.min(4)).min(10));
                let retry_at = Instant::now() + wait;
                loop {
                    if shared.stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if Instant::now() >= retry_at {
                        tracing::info!("vídeo: tentando de novo (tentativa {failures})");
                        break;
                    }
                    match rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(VideoCmd::Reconfigure(next)) => {
                            settings = next;
                            failures = 0;
                            break;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            }
        }
    }
}

struct Layer {
    id: u8,
    conv: Nv12Converter,
    enc: HwEncoder,
    pacer: FramePacer,
    pending: Option<(ID3D11Texture2D, i64)>,
    last_nv12: Option<ID3D11Texture2D>,
    last_submit: Instant,
    /// Desde quando há um quadro esperando o encoder aceitar (detecção de travamento).
    pending_since: Option<Instant>,
    /// Último quadro entregue ao encoder que ainda não voltou codificado.
    awaiting_output: Option<Instant>,
    seq: u64,
    kbps: u32,
    mode: EncoderMode,
}

/// Tempo sem o encoder aceitar ou devolver um quadro até considerá-lo travado.
const ENCODER_STALL: Duration = Duration::from_millis(2500);

/// Segundos seguidos com o encoder sendo o gargalo antes de desligar o modo de baixa latência.
const ENCODER_BOUND_SECS: u32 = 3;

/// Placas (`D3D::adapter_key`) em que o modo de baixa latência já limitou o fps nesta execução do app:
/// a próxima transmissão começa sem ele.
static NO_LOW_LATENCY: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// O encoder, e não a fonte, está limitando o fps: entrega bem menos quadros do que chegam e cada um
/// ocupa quase todo o intervalo entre quadros. É o sinal de 1 quadro em voo por vez com o encoder lento
/// (visto na AMD com baixa latência: ~27 ms por quadro, ~26 fps com a fonte em 45).
fn encoder_bound(src_fps: f32, max_fps: u32, enc_fps: f32, encode_ms: f32) -> bool {
    let expected = src_fps.min(max_fps as f32);
    expected >= 20.0 && enc_fps < expected * 0.8 && encode_ms * expected > 800.0
}

impl Layer {
    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn new(d3d: &D3D, id: u8, codec: VideoCodec, w: u32, h: u32, fps: u32, kbps: u32, mode: EncoderMode, low_latency: bool) -> Result<Self> {
        let conv = Nv12Converter::new(d3d, w, h)?;
        let cfg = EncoderConfig {
            codec,
            width: w,
            height: h,
            fps,
            bitrate_bps: kbps * 1000,
            compat: mode == EncoderMode::Compat,
            low_latency: low_latency && mode == EncoderMode::Auto,
        };
        let enc = if mode == EncoderMode::Software {
            HwEncoder::new_software(&d3d.device, d3d.adapter_luid, cfg)?
        } else {
            HwEncoder::new(&d3d.device, d3d.adapter_luid, cfg)?
        };
        Ok(Self {
            id,
            conv,
            enc,
            pacer: FramePacer::new(fps),
            pending: None,
            last_nv12: None,
            last_submit: Instant::now(),
            pending_since: None,
            awaiting_output: None,
            seq: 0,
            kbps,
            mode,
        })
    }

    fn info(&self) -> VideoInfo {
        VideoInfo {
            codec: to_proto(self.enc.info.codec),
            width: self.enc.config.width,
            height: self.enc.config.height,
            fps: self.enc.config.fps,
            bitrate_kbps: self.kbps,
            encoder: self.enc.info.name.clone(),
        }
    }

    fn offer(&mut self, tex: &ID3D11Texture2D, w: u32, h: u32, now: Instant, pts: i64, force: bool) -> Result<()> {
        if force || self.pacer.accept(now) {
            let nv12 = self.conv.convert(tex, w, h).with_context(|| format!("conversão {w}x{h}"))?;
            self.last_nv12 = Some(nv12.clone());
            if self.pending.is_none() {
                self.pending_since = Some(now);
            }
            self.pending = Some((nv12, pts));
        }
        Ok(())
    }

    fn pump(&mut self, shared: &Shared, preview: Option<&Arc<dyn HostPreviewSink>>) -> Result<(u32, u64, f64, u64)> {
        let host = &shared.host;
        // Se alguém pediu um keyframe enquanto a janela transmitida está 100% parada (sem frames novos do WGC),
        // recodifica a última textura NV12 imediatamente para que a tela apareça na hora!
        if self.pending.is_none() && host.has_keyframe_needed(self.id) && self.last_submit.elapsed() >= Duration::from_millis(35) {
            if let Some(nv12) = self.last_nv12.clone() {
                self.pending = Some((nv12, now_us()));
                self.pending_since.get_or_insert_with(Instant::now);
            }
        }

        if self.pending.is_some() && self.enc.can_accept() {
            let (tex, pts) = self.pending.take().unwrap();
            if host.take_keyframe_request(self.id) {
                self.enc.request_keyframe();
            }
            self.enc.encode(&tex, pts * 10)?;
            self.last_submit = Instant::now();
            self.pending_since = None;
            self.awaiting_output.get_or_insert(self.last_submit);
        }
        let (mut n, mut bytes, mut ms, mut keys) = (0, 0, 0.0, 0);
        while let Some(out) = self.enc.try_recv() {
            let f = out?;
            self.awaiting_output = None;
            let header = VideoHeader { seq: self.seq, pts_us: f.pts_100ns / 10, keyframe: f.keyframe, layer: self.id };
            self.seq += 1;
            n += 1;
            bytes += f.data.len() as u64;
            ms += f.encode_latency.as_secs_f64() * 1000.0;
            keys += f.keyframe as u64;
            if self.id == LAYER_ORIGINAL && f.keyframe {
                *shared.last_idr.lock().unwrap() = Some((header, f.data.clone()));
            }
            if let Some(p) = preview {
                p.frame(&header, &f.data);
            }
            host.send_video(&VideoPacket::new(header, &f.data));
        }
        Ok((n, bytes, ms, keys))
    }

    /// O encoder parou de aceitar quadros ou de devolvê-los (fila assíncrona do MFT travada).
    fn stalled(&self) -> bool {
        self.pending_since.is_some_and(|t| t.elapsed() > ENCODER_STALL)
            // Só conta se quadros novos continuaram entrando: encoders com 1 quadro de atraso seguram o
            // último até chegar o próximo, o que é normal com a tela parada.
            || self.awaiting_output.is_some_and(|t| t.elapsed() > ENCODER_STALL && self.last_submit > t)
    }

    /// Esquece o quadro parado na fila (a camada ficou pausada; não conta como travamento).
    fn reset_queue(&mut self) {
        self.pending = None;
        self.pending_since = None;
        self.awaiting_output = None;
    }
}

/// Camada extra (720p ou 480p) criada quando algum espectador pede e desligada 5 s depois do último.
struct OnDemandLayer {
    id: u8,
    label: &'static str,
    layer: Option<Layer>,
    idle_since: Option<Instant>,
    /// Depois de uma falha ao criar, espera antes de tentar de novo (antes tentava a cada 5 ms).
    retry_at: Option<Instant>,
    bytes: u64,
}

const ON_DEMAND_IDLE: Duration = Duration::from_secs(5);
const ON_DEMAND_RETRY: Duration = Duration::from_secs(5);

impl OnDemandLayer {
    fn new(id: u8, label: &'static str) -> Self {
        Self { id, label, layer: None, idle_since: None, retry_at: None, bytes: 0 }
    }

    /// Cria a camada se alguém quer e ela não existe; desliga depois de um tempo sem ninguém.
    fn manage(&mut self, shared: &Shared, want: bool, create: impl FnOnce() -> Result<Layer>) {
        if !want {
            self.retry_at = None;
            if self.layer.is_some() && self.idle_since.get_or_insert_with(Instant::now).elapsed() > ON_DEMAND_IDLE {
                self.layer = None;
            }
            return;
        }
        self.idle_since = None;
        if self.layer.is_some() || self.retry_at.is_some_and(|t| Instant::now() < t) {
            return;
        }
        match create() {
            Ok(l) => {
                shared.info.lock().unwrap().video[self.id as usize] = Some(l.info());
                shared.publish_info();
                self.layer = Some(l);
                self.retry_at = None;
            }
            Err(e) => {
                tracing::warn!("camada {} indisponível: {e:#}", self.label);
                self.retry_at = Some(Instant::now() + ON_DEMAND_RETRY);
            }
        }
    }

    fn offer(&mut self, tex: &ID3D11Texture2D, w: u32, h: u32, now: Instant, pts: i64) -> Result<()> {
        match self.layer.as_mut() {
            Some(l) => l.offer(tex, w, h, now, pts, false),
            None => Ok(()),
        }
    }

    /// Codifica e envia; se o encoder travar ou falhar, descarta (é recriada no próximo ciclo).
    fn pump(&mut self, shared: &Shared) {
        let Some(l) = self.layer.as_mut() else { return };
        let healthy = match l.pump(shared, None) {
            Ok((_, b, _, _)) => {
                self.bytes += b;
                !l.stalled()
            }
            Err(err) => {
                tracing::warn!("camada {}: {err:#}", self.label);
                false
            }
        };
        if !healthy {
            tracing::warn!("encoder da camada {} travou; recriando", self.label);
            self.layer = None;
        }
    }

    /// Ajusta o bitrate da camada ao vivo (segue a original quando o ABR ou quem transmite muda a dela).
    fn set_kbps(&mut self, shared: &Shared, kbps: u32) {
        let Some(l) = self.layer.as_mut() else { return };
        if l.kbps == kbps {
            return;
        }
        l.enc.set_bitrate(kbps * 1000);
        l.kbps = kbps;
        shared.info.lock().unwrap().video[self.id as usize] = Some(l.info());
        shared.publish_info();
    }

    fn take_kbps(&mut self, el: Duration) -> u32 {
        let kbps = (self.bytes as f64 * 8.0 / el.as_secs_f64() / 1000.0) as u32;
        self.bytes = 0;
        kbps
    }
}

/// Estado do ABR por espectador.
#[derive(Default)]
struct AbrViewer {
    prev_drops: u64,
    base_rtt: Option<f64>,
    /// Segundos seguidos com sinal de congestionamento (para não reagir a um pico isolado).
    congested_streak: u32,
    /// Segundos seguidos limpos desde o último degrau (enquanto está rebaixado pelo ABR).
    clean_while_down: u32,
    /// Quantas vezes já saiu da original nesta sessão (dobra o tempo até tentar subir de novo).
    demotions: u32,
    /// Camada vista na última rodada (para notar entrada e trocas, inclusive as manuais).
    last_layer: Option<u8>,
    /// Segundos que ainda faltam de carência depois de entrar ou trocar de camada.
    settling: u32,
}

impl AbrViewer {
    /// Aplica a carência de `SETTLE_SECS` depois de entrar ou trocar de camada (chamado 1× por segundo).
    fn settle(&mut self, layer: u8, congested: bool) -> bool {
        if self.last_layer != Some(layer) {
            self.last_layer = Some(layer);
            self.settling = SETTLE_SECS;
            self.congested_streak = 0;
        }
        if self.settling > 0 {
            self.settling -= 1;
            return false;
        }
        congested
    }
}

/// ABR (controle adaptativo) com dois níveis:
/// 1. **Um espectador fraco no meio de vários bons** → só ele desce um degrau (`MediaHost::auto_set_layer`):
///    original → 720p → 480p. A 720p só existe quando a original é maior que 720p; sem ela, desce direto
///    para a 480p. O vídeo é codificado uma vez por camada; baixar o bitrate de todos por causa de um
///    Wi-Fi ruim piorava a imagem da sala inteira.
/// 2. **A maioria (ou o único espectador) congestionada** → o gargalo provavelmente é o upload de quem
///    transmite: reduz o bitrate da camada original (AIMD: -18 % por segundo, sobe devagar).
/// Quem foi rebaixado sobe um degrau por vez (480p → 720p → original) a cada período limpo de 30 s
/// (60 s, 120 s, 240 s nas próximas vezes que sair da original). Se o espectador escolher a qualidade
/// manualmente, o ABR respeita por 90 s (e não mexe mais em quem escolheu 720p ou 480p na mão).
struct AbrController {
    last_target: u32,
    effective: u32,
    clean_secs: u32,
    viewers: HashMap<EndpointId, AbrViewer>,
}

/// Segundos seguidos de congestionamento antes de rebaixar um espectador individual.
const DEMOTE_AFTER_SECS: u32 = 2;
const PROMOTE_BASE_SECS: u32 = 30;
/// Carência depois de entrar ou trocar de camada: a espera pelo keyframe, o keyframe grande e a fila
/// do espectador recomeçando parecem rede ruim por 1–2 s. Sem ela, quem entrava ou subia de camada era
/// rebaixado 2 s depois (e na 720p descia de novo para a 480p), em cascata, mesmo com rede boa.
const SETTLE_SECS: u32 = 3;

impl AbrController {
    fn new(initial_kbps: u32) -> Self {
        Self { last_target: initial_kbps, effective: initial_kbps, clean_secs: 0, viewers: HashMap::new() }
    }

    fn signals_congestion(st: &mut AbrViewer, v: &ViewerStats) -> bool {
        let delta_drops = v.dropped_frames.saturating_sub(st.prev_drops);
        st.prev_drops = v.dropped_frames;
        let mut congested = delta_drops >= 3 || v.late_frames > 6;
        if v.rtt_ms > 0.5 {
            let base = st.base_rtt.get_or_insert(v.rtt_ms);
            if v.rtt_ms < *base {
                *base = v.rtt_ms;
            } else if v.rtt_ms > *base * 2.1 + 45.0 {
                congested = true;
            }
        }
        congested
    }

    fn update(&mut self, target_kbps: u32, host: &MediaHost) -> u32 {
        let stats = host.viewer_stats();
        // Primeiro degrau abaixo da original.
        let first_step = if host.medium_available() { LAYER_MEDIUM } else { LAYER_ECONOMY };
        self.viewers.retain(|id, _| stats.iter().any(|v| v.id == Some(*id)));
        if target_kbps != self.last_target {
            // O host mudou a qualidade na mão: recomeça do alvo novo.
            self.last_target = target_kbps;
            self.effective = target_kbps;
            self.clean_secs = 0;
        }

        // Espectadores na original com caminho direto (os que o encoder original realmente alimenta).
        let mut active = 0usize;
        let mut congested: Vec<(EndpointId, bool)> = Vec::new(); // (id, pode ser rebaixado sozinho)
        for v in stats.iter().filter(|v| v.direct && !v.relay_blocked) {
            let Some(id) = v.id else { continue };
            let st = self.viewers.entry(id).or_default();
            // Mede sempre (mantém a contagem de descartes e o RTT mínimo em dia), mas ignora durante a carência.
            let raw = Self::signals_congestion(st, v);
            let is_congested = st.settle(v.layer, raw);
            if v.layer == LAYER_ORIGINAL {
                active += 1;
                st.clean_while_down = 0;
                if is_congested {
                    st.congested_streak += 1;
                    let has_children = v.free_relay_slots < v.relay_slots;
                    congested.push((id, !has_children && !v.manual_hold));
                } else {
                    st.congested_streak = 0;
                }
            } else if v.auto_layer {
                // Rebaixado pelo ABR: se continuar ruim na 720p, desce para a 480p; limpo por um tempo,
                // sobe um degrau (480p → 720p → original).
                if is_congested {
                    st.clean_while_down = 0;
                    st.congested_streak += 1;
                    if v.layer == LAYER_MEDIUM
                        && st.congested_streak >= DEMOTE_AFTER_SECS
                        && host.auto_set_layer(id, LAYER_ECONOMY)
                    {
                        st.congested_streak = 0;
                        tracing::info!("ABR: espectador {} desceu de 720p para 480p", id.fmt_short());
                    }
                } else {
                    st.congested_streak = 0;
                    st.clean_while_down += 1;
                    let wait = PROMOTE_BASE_SECS << st.demotions.saturating_sub(1).min(3);
                    let up = if v.layer == LAYER_ECONOMY && host.medium_available() { LAYER_MEDIUM } else { LAYER_ORIGINAL };
                    if st.clean_while_down >= wait && host.auto_set_layer(id, up) {
                        st.clean_while_down = 0;
                        let name = if up == LAYER_MEDIUM { "720p" } else { "a original" };
                        tracing::info!("ABR: espectador {} subiu para {name}", id.fmt_short());
                    }
                }
            }
        }

        if active == 0 {
            self.effective = target_kbps;
            self.clean_secs = 0;
            return self.effective;
        }

        // Minoria congestionada numa sala com 2+ espectadores: rebaixa só quem está ruim.
        let minority = active >= 2 && congested.len() * 2 <= active;
        let mut reduce_all = !congested.is_empty();
        if minority {
            let mut all_handled = true;
            for (id, demotable) in &congested {
                let st = self.viewers.get_mut(id).expect("inserido acima");
                if !demotable {
                    all_handled = false;
                } else if st.congested_streak >= DEMOTE_AFTER_SECS && host.auto_set_layer(*id, first_step) {
                    st.demotions += 1;
                    st.congested_streak = 0;
                    let name = if first_step == LAYER_MEDIUM { "720p" } else { "480p" };
                    tracing::info!("ABR: espectador {} rebaixado para {name} (conexão dele)", id.fmt_short());
                }
            }
            // Enquanto espera os 2 s para rebaixar, não mexe no bitrate dos outros.
            reduce_all = !all_handled;
        }

        let floor = (target_kbps * 35 / 100).max(1200).min(target_kbps);
        if reduce_all {
            self.effective = (self.effective * 82 / 100).max(floor);
            self.clean_secs = 0;
        } else if congested.is_empty() && self.effective < target_kbps {
            self.clean_secs += 1;
            if self.clean_secs >= 3 {
                let step = (target_kbps / 12).max(250);
                self.effective = (self.effective + step).min(target_kbps);
            }
        }
        self.effective
    }
}

/// Cria a camada original no modo pedido; se o encoder recusar, desce os degraus até o software.
fn build_original(d3d: &D3D, s: &VideoSettings, src: (u32, u32), kbps: u32, mut mode: EncoderMode, low_latency: bool) -> Result<Layer> {
    loop {
        let soft = mode == EncoderMode::Software;
        let codec = if mode == EncoderMode::Auto { s.codec } else { VideoCodec::H264 };
        let (w, h) = output_size(src.0, src.1, if soft { s.max_height.min(SOFTWARE_MAX_HEIGHT) } else { s.max_height });
        let fps = if soft { s.fps.min(SOFTWARE_MAX_FPS) } else { s.fps };
        let kbps = if soft { kbps.min(SOFTWARE_MAX_KBPS) } else { kbps };
        match Layer::new(d3d, LAYER_ORIGINAL, codec, w, h, fps, kbps, mode, low_latency) {
            Ok(l) => {
                let ll = if l.enc.config.low_latency { " · baixa latência" } else { "" };
                tracing::info!("encoder: {} · {} · {w}x{h}@{fps} · {kbps} kbps · modo {mode}{ll}", l.enc.info.name, codec.name());
                return Ok(l);
            }
            Err(e) if !soft => {
                tracing::warn!("encoder no modo {mode} recusou ({e:#}); tentando o próximo modo");
                mode = mode.next();
            }
            Err(e) => return Err(e),
        }
    }
}

/// Recria o encoder da camada original e reaproveita a última imagem (se o tamanho não mudou), para
/// a prévia e quem assiste não ficarem sem imagem até o próximo quadro da fonte.
fn rebuild_original(
    d3d: &D3D,
    s: &VideoSettings,
    src: (u32, u32),
    old: Layer,
    mode: EncoderMode,
    low_latency: bool,
) -> Result<Layer> {
    let carry = old.last_nv12.clone();
    let old_dims = (old.enc.config.width, old.enc.config.height);
    let kbps = old.kbps;
    drop(old);
    let mut original = build_original(d3d, s, src, kbps, mode, low_latency)?;
    // A última imagem só serve se o tamanho não mudou (o modo software reduz para 720p).
    if let Some(t) = carry.filter(|_| old_dims == (original.enc.config.width, original.enc.config.height)) {
        original.pending = Some((t, now_us()));
        original.pending_since = Some(Instant::now());
    }
    Ok(original)
}

/// Atualiza informações, prévia e telemetria depois de trocar o encoder da camada original.
fn announce_original(shared: &Shared, original: &Layer, adapter_key: &str) {
    let vinfo = original.info();
    shared.info.lock().unwrap().video[0] = Some(vinfo.clone());
    shared.publish_info();
    if let Some(ps) = shared.preview_sink.lock().unwrap().as_ref() {
        ps.info(&vinfo);
    }
    let mut st = shared.stats.lock().unwrap();
    st.width = original.enc.config.width;
    st.height = original.enc.config.height;
    st.encoder = original.enc.info.name.clone();
    st.encoder_mode = original.mode;
    st.adapter_key = adapter_key.to_string();
}

fn run_pipeline(
    shared: &Shared,
    s: &VideoSettings,
    rx: &Receiver<VideoCmd>,
    ready: &mut Option<mpsc::SyncSender<Result<()>>>,
) -> Result<Option<VideoSettings>> {
    let host = &shared.host;
    if !s.target.is_alive() {
        anyhow::bail!("a janela compartilhada foi fechada");
    }
    let d3d = D3D::new(Some(s.target.monitor()))?;
    let mut cap = VideoSource::start(&d3d, &s.target, s.show_cursor)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let first = loop {
        if shared.stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        if let Some(f) = cap.next_frame(Duration::from_millis(250))? {
            break f;
        }
        if Instant::now() > deadline {
            anyhow::bail!("a fonte não está gerando imagem (janela minimizada?)");
        }
    };
    let mut src = (first.width, first.height);
    let (ew, eh) = output_size(first.width, first.height, ECONOMY_HEIGHT);
    let (mw, mh) = output_size(first.width, first.height, MEDIUM_HEIGHT);

    let initial_kbps = shared.bitrate_kbps.load(Ordering::Relaxed);
    *shared.last_idr.lock().unwrap() = None;
    let learned = s.learned_modes.iter().find(|(k, _)| *k == d3d.adapter_key).map(|(_, m)| *m);
    tracing::info!(
        "transmissão: {} · placa {} · fonte {}x{} · modo inicial {}",
        // Sem o título da janela: ele pode ter conteúdo pessoal e o log vai para o diagnóstico.
        match &s.target {
            CaptureTarget::Window { exe, .. } => format!("janela de {exe}"),
            CaptureTarget::Monitor { width, height, .. } => format!("monitor {width}x{height}"),
            CaptureTarget::Camera { name, .. } => format!("câmera {name}"),
        },
        d3d.adapter_key,
        src.0,
        src.1,
        learned.unwrap_or_default()
    );
    let mut low_latency = !NO_LOW_LATENCY.lock().unwrap().contains(&d3d.adapter_key);
    let mut original = build_original(&d3d, s, src, initial_kbps, learned.unwrap_or_default(), low_latency)?;

    // Autoteste: o encoder precisa devolver o primeiro quadro antes de anunciarmos a transmissão. Sem
    // isso, um encoder que trava logo no início (visto em GPUs antigas) fazia quem assiste ver a
    // imagem piscar a cada recriação e depois ficar preta.
    loop {
        // Já converte o primeiro quadro capturado na hora para que a prévia saia em milissegundos!
        original.offer(&first.texture, first.width, first.height, Instant::now(), now_us(), true)?;
        let t0 = Instant::now();
        let mut ok = false;
        while t0.elapsed() < Duration::from_millis(1500) {
            match original.pump(shared, None) {
                Ok((n, ..)) if n > 0 => {
                    ok = true;
                    break;
                }
                Ok(_) => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => {
                    tracing::warn!("autoteste do encoder: {e:#}");
                    break;
                }
            }
        }
        if ok || original.mode == EncoderMode::Software {
            break;
        }
        let next = original.mode.next();
        tracing::warn!("autoteste: {} (modo {}) não devolveu o 1º quadro; tentando modo {next}", original.enc.info.name, original.mode);
        drop(original);
        original = build_original(&d3d, s, src, initial_kbps, next, low_latency)?;
    }
    drop(first);

    let mut economy = OnDemandLayer::new(LAYER_ECONOMY, "480p");
    let mut medium = OnDemandLayer::new(LAYER_MEDIUM, "720p");
    host.set_medium_available(medium_possible(&original));
    announce_original(shared, &original, &d3d.adapter_key);
    {
        let mut st = shared.stats.lock().unwrap();
        st.target_kbps = initial_kbps;
        st.effective_kbps = initial_kbps;
        st.error = None;
        st.error_kind = None;
    }
    if let Some(r) = ready.take() {
        let _ = r.send(Ok(()));
    }

    let mut abr = AbrController::new(initial_kbps);
    let mut was_original_active = true;
    let mut last_frame = Instant::now();
    let mut window = Instant::now();
    let (mut w_frames, mut w_bytes, mut w_src, mut w_ms) = (0u32, 0u64, 0u32, 0f64);
    let mut keyframes = 0u64;
    let mut stalls: Vec<Instant> = Vec::new();
    let mut encoder_bound_secs = 0u32;

    while !shared.stop.load(Ordering::Relaxed) {
        match rx.try_recv() {
            Ok(VideoCmd::Reconfigure(next)) => return Ok(Some(next)),
            Err(mpsc::TryRecvError::Disconnected) => return Ok(None),
            Err(mpsc::TryRecvError::Empty) => {}
        }

        let want_economy = host.wants_layer(LAYER_ECONOMY);
        let want_medium = host.wants_layer(LAYER_MEDIUM);
        let preview_on = shared.preview_enabled.load(Ordering::Acquire);
        // A camada original é codificada SEMPRE enquanto a transmissão existe (v0.5.0). Antes ela pausava
        // sem espectadores e sem prévia; na prática a prévia congelava, a telemetria mostrava 0 fps e quem
        // entrava esperava o encoder "acordar". O custo do encoder de hardware com a tela parada é quase
        // zero (a captura só entrega quadro quando algo muda).
        let want_original = true;

        if want_original && !was_original_active {
            original.reset_queue();
            host.request_keyframe_immediate(LAYER_ORIGINAL);
        }
        was_original_active = want_original;

        // As camadas extras usam o mesmo tipo de encoder que já se provou funcionar na original.
        let mode = original.mode;
        let ll = low_latency;
        economy.manage(shared, want_economy, || {
            Layer::new(&d3d, LAYER_ECONOMY, VideoCodec::H264, ew, eh, s.fps.min(30), ECONOMY_KBPS, mode, ll)
        });
        let medium_fps = original.enc.config.fps;
        let medium_rate = medium_kbps(original.kbps);
        medium.manage(shared, want_medium, || {
            Layer::new(&d3d, LAYER_MEDIUM, VideoCodec::H264, mw, mh, medium_fps, medium_rate, mode, ll)
        });

        let wait_ms = if want_original || want_economy || want_medium { 5 } else { 25 };
        if let Some(frame) = cap.next_frame(Duration::from_millis(wait_ms))? {
            w_src += 1;
            last_frame = Instant::now();
            src = (frame.width, frame.height);
            let now = Instant::now();
            let pts = now_us();
            if want_original {
                original.offer(&frame.texture, frame.width, frame.height, now, pts, false)?;
            }
            economy.offer(&frame.texture, frame.width, frame.height, now, pts)?;
            medium.offer(&frame.texture, frame.width, frame.height, now, pts)?;
        }

        if want_original {
            let preview_ref = if preview_on { shared.preview_sink.lock().unwrap().clone() } else { None };
            let failure = match original.pump(shared, preview_ref.as_ref()) {
                Ok((n, b, ms, k)) => {
                    (w_frames, w_bytes, w_ms) = (w_frames + n, w_bytes + b, w_ms + ms);
                    keyframes += k;
                    original.stalled().then(|| "parou de responder".to_string())
                }
                Err(e) => Some(format!("{e:#}")),
            };
            if let Some(why) = failure {
                // Antes, o encoder de hardware podia travar em silêncio: a prévia congelava e a sala via
                // 0 fps até reiniciar a transmissão. Agora ele é recriado na hora; se travar de novo em
                // 90 s, sobe um degrau (auto → compatível → software 720p30).
                stalls.retain(|t: &Instant| t.elapsed() < Duration::from_secs(90));
                stalls.push(Instant::now());
                let mode = if stalls.len() >= 2 {
                    stalls.clear();
                    original.mode.next()
                } else {
                    original.mode
                };
                tracing::warn!("encoder {} (modo {}) {why}; recriando no modo {mode}", original.enc.info.name, original.mode);
                original = rebuild_original(&d3d, s, src, original, mode, low_latency)?;
                announce_original(shared, &original, &d3d.adapter_key);
                // Ao subir para compatível/software a camada 720p deixa de existir.
                host.set_medium_available(medium_possible(&original));
                host.request_keyframe_immediate(LAYER_ORIGINAL);
            }
        }
        economy.pump(shared);
        medium.pump(shared);

        let el = window.elapsed();
        if el >= Duration::from_secs(1) {
            let target_kbps = shared.bitrate_kbps.load(Ordering::Relaxed);
            let effective_kbps = abr.update(target_kbps, host);
            if effective_kbps != original.kbps {
                original.enc.set_bitrate(effective_kbps * 1000);
                original.kbps = effective_kbps;
                shared.info.lock().unwrap().video[0] = Some(original.info());
                shared.publish_info();
            }
            medium.set_kbps(shared, medium_kbps(effective_kbps));

            let enc_fps = w_frames as f32 / el.as_secs_f32();
            let src_fps = w_src as f32 / el.as_secs_f32();
            let encode_ms = if w_frames > 0 { (w_ms / w_frames as f64) as f32 } else { 0.0 };
            // Baixa latência virou gargalo (1 quadro em voo e encoder lento): recria sem ela. Fica
            // lembrado por placa até fechar o app. 480p e 720p são recriadas no próximo ciclo, também sem ela.
            if original.enc.config.low_latency && encoder_bound(src_fps, original.enc.config.fps, enc_fps, encode_ms) {
                encoder_bound_secs += 1;
            } else {
                encoder_bound_secs = 0;
            }
            if encoder_bound_secs >= ENCODER_BOUND_SECS {
                encoder_bound_secs = 0;
                low_latency = false;
                NO_LOW_LATENCY.lock().unwrap().push(d3d.adapter_key.clone());
                tracing::info!(
                    "encoder {} limitado a {enc_fps:.0} fps com a fonte em {src_fps:.0} fps ({encode_ms:.0} ms por quadro); recriando sem baixa latência",
                    original.enc.info.name
                );
                let mode = original.mode;
                original = rebuild_original(&d3d, s, src, original, mode, false)?;
                announce_original(shared, &original, &d3d.adapter_key);
                host.request_keyframe_immediate(LAYER_ORIGINAL);
                economy.layer = None;
                medium.layer = None;
            }

            let mut st = shared.stats.lock().unwrap();
            st.fps = enc_fps;
            st.source_fps = src_fps;
            st.kbps = (w_bytes as f64 * 8.0 / el.as_secs_f64() / 1000.0) as u32;
            st.target_kbps = target_kbps;
            st.effective_kbps = effective_kbps;
            st.abr_active = effective_kbps < target_kbps;
            st.encode_ms = encode_ms;
            st.keyframes = keyframes;
            st.economy_active = economy.layer.is_some();
            st.economy_kbps = economy.take_kbps(el);
            st.medium_active = medium.layer.is_some();
            st.medium_kbps = medium.take_kbps(el);
            st.source_paused = last_frame.elapsed() > Duration::from_secs(2);
            st.error = if !s.target.is_alive() { Some("a janela compartilhada foi fechada".into()) } else { None };
            st.error_kind = None;
            window = Instant::now();
            (w_frames, w_bytes, w_src, w_ms) = (0, 0, 0, 0.0);
        }
    }
    Ok(None)
}

fn audio_loop(sources: Vec<Arc<SourceBuffer>>, host: &MediaHost, stop: &AtomicBool) -> Result<()> {
    let mut enc = AudioEncoder::new(128_000)?;
    let mixer = AudioMixer::new(sources);
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut err = None;
    let mut silent_frames = 0u32;
    mixer.run(|frame| {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        if host.viewer_count() == 0 {
            return true;
        }
        let is_silent = frame.samples.iter().all(|s| s.abs() < 1e-5);
        if is_silent {
            silent_frames = silent_frames.saturating_add(1);
            if silent_frames > 5 {
                return true;
            }
        } else {
            silent_frames = 0;
        }
        match enc.encode(frame.samples) {
            Ok(pkt) => {
                let seq = SEQ.fetch_add(1, Ordering::Relaxed);
                host.send_audio(AudioHeader { seq, pts_us: now_us() }, pkt);
                true
            }
            Err(e) => {
                err = Some(e);
                false
            }
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn medium_bitrate_follows_original() {
        assert_eq!(medium_kbps(8000), 3600); // ~45 % da original
        assert_eq!(medium_kbps(12000), 4500); // teto
        assert_eq!(medium_kbps(3000), 2000); // piso
        assert_eq!(medium_kbps(2000), 1500); // ABR derrubou a original: nunca acima de 3/4 dela
    }

    #[test]
    fn abr_ignores_congestion_right_after_joining_or_switching() {
        let mut st = AbrViewer::default();
        // Entrou: os primeiros segundos (espera do keyframe) não contam.
        for _ in 0..SETTLE_SECS {
            assert!(!st.settle(LAYER_ORIGINAL, true));
        }
        assert!(st.settle(LAYER_ORIGINAL, true));
        assert!(!st.settle(LAYER_ORIGINAL, false));
        // Trocou de camada (ABR ou manual): nova carência.
        for _ in 0..SETTLE_SECS {
            assert!(!st.settle(LAYER_MEDIUM, true));
        }
        assert!(st.settle(LAYER_MEDIUM, true));
    }

    #[test]
    fn encoder_bound_only_when_the_encoder_is_the_bottleneck() {
        // Medido na RX 9070 XT com baixa latência: fonte 45 fps, encoder 26 fps a ~27 ms por quadro.
        assert!(encoder_bound(45.0, 60, 26.0, 27.3));
        // Sem baixa latência na mesma placa: acompanha a fonte.
        assert!(!encoder_bound(45.0, 60, 45.0, 12.4));
        // Encoder rápido em 60 fps.
        assert!(!encoder_bound(60.0, 60, 59.0, 5.6));
        // Tela quase parada: pouco quadro não é gargalo.
        assert!(!encoder_bound(8.0, 60, 4.0, 30.0));
        // Fonte acima do limite configurado (30 fps): compara com 30, não com a fonte.
        assert!(!encoder_bound(60.0, 30, 29.0, 20.0));
        // Quadros perdidos por outro motivo, com o encoder folgado: não é o encoder.
        assert!(!encoder_bound(45.0, 60, 30.0, 6.0));
    }
}
