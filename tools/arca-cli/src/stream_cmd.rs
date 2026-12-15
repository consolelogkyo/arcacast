use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Result};
use arca_capture::audio::{list_audio_apps, LoopbackMode};
use arca_capture::video::{list_monitors, list_windows, CaptureTarget};
use arca_engine::{AudioSelection, HostConfig, HostSession, VideoSettings, ViewerSession, VideoSink, WatchOptions};
use arca_net::media::{HostEvent, JoinPolicy, MediaHost};
use arca_net::identity;
use arca_proto::{Codec, Control, VideoHeader, ALPN_MEDIA, LAYER_ECONOMY, LAYER_MEDIUM, LAYER_ORIGINAL};
use bytes::Bytes;
use clap::Subcommand;

use crate::video_cmd::CodecArg;

#[derive(Subcommand)]
pub enum StreamCmd {
    /// Transmite uma janela/monitor + áudio de apps
    Host {
        #[arg(long)]
        profile: Option<String>,
        #[arg(long)]
        window: Option<String>,
        #[arg(long)]
        monitor: Option<usize>,
        /// Apps cujo áudio vai junto (nome ou PID). Repetível.
        #[arg(short, long = "audio")]
        audio: Vec<String>,
        #[arg(long, value_enum, default_value = "h264")]
        codec: CodecArg,
        #[arg(long, default_value_t = 1080)]
        height: u32,
        #[arg(long, default_value_t = 60)]
        fps: u32,
        #[arg(long, default_value_t = 6000)]
        bitrate: u32,
        /// Encerra depois de N segundos (0 = até Ctrl+C)
        #[arg(long, default_value_t = 0)]
        secs: u64,
        /// Espectadores ligados diretamente; os demais são redirecionados na árvore
        #[arg(long, default_value_t = 5)]
        max_direct: usize,
        /// Exige aprovação (aprova automaticamente nomes contendo "ok")
        #[arg(long)]
        ask: bool,
        /// Força o modo do encoder: auto, compat ou software
        #[arg(long, default_value = "auto")]
        encoder_mode: String,
    },
    /// Assiste a uma transmissão
    Watch {
        host: String,
        #[arg(long)]
        profile: Option<String>,
        #[arg(long, default_value_t = 10)]
        secs: u64,
        /// Grava o vídeo recebido (formato .arcv, para o teste WebCodecs)
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Quantos outros espectadores este nó aceita repassar (0 = nenhum)
        #[arg(long, default_value_t = 0)]
        relay_slots: usize,
        /// Pede a camada econômica (480p)
        #[arg(long)]
        economy: bool,
        /// Pede a camada intermediária (720p)
        #[arg(long, conflicts_with = "economy")]
        medium: bool,
    },
}

pub fn run(cmd: StreamCmd) -> Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async move {
        match cmd {
            StreamCmd::Host { profile, window, monitor, audio, codec, height, fps, bitrate, secs, max_direct, ask, encoder_mode } => {
                host(profile, window, monitor, audio, codec, height, fps, bitrate, secs, max_direct, ask, encoder_mode).await
            }
            StreamCmd::Watch { host, profile, secs, out, relay_slots, economy, medium } => {
                let layer = if medium { LAYER_MEDIUM } else if economy { LAYER_ECONOMY } else { LAYER_ORIGINAL };
                watch(host, profile, secs, out, relay_slots, layer).await
            }
        }
    })
}

fn pick_target(window: Option<String>, monitor: Option<usize>) -> Result<CaptureTarget> {
    if let Some(n) = window {
        let n = n.to_lowercase();
        return list_windows()?
            .into_iter()
            .find(|w| matches!(w, CaptureTarget::Window { title, .. } if title.to_lowercase().contains(&n)))
            .ok_or_else(|| anyhow::anyhow!("janela não encontrada"));
    }
    let mons = list_monitors()?;
    let i = monitor.unwrap_or_else(|| mons.iter().position(|m| matches!(m, CaptureTarget::Monitor { primary: true, .. })).unwrap_or(0));
    mons.into_iter().nth(i).ok_or_else(|| anyhow::anyhow!("monitor {i} não existe"))
}

#[allow(clippy::too_many_arguments)]
async fn host(
    profile: Option<String>,
    window: Option<String>,
    monitor: Option<usize>,
    audio: Vec<String>,
    codec: CodecArg,
    height: u32,
    fps: u32,
    bitrate: u32,
    secs: u64,
    max_direct: usize,
    ask: bool,
    encoder_mode: String,
) -> Result<()> {
    let target = pick_target(window, monitor)?;
    let mode = arca_engine::EncoderMode::parse(&encoder_mode).ok_or_else(|| anyhow::anyhow!("modo inválido: {encoder_mode}"))?;
    let adapter_key = arca_capture::video::D3D::new(Some(target.monitor()))?.adapter_key;
    let learned_modes = vec![(adapter_key, mode)];
    let apps = list_audio_apps()?;
    let mut sel = Vec::new();
    for spec in audio {
        let (pid, name) = match spec.parse::<u32>() {
            Ok(pid) => (pid, format!("pid {pid}")),
            Err(_) => {
                let n = spec.trim_end_matches(".exe").to_lowercase();
                let Some(a) = apps.iter().find(|a| a.name.to_lowercase() == n) else { bail!("app de áudio '{spec}' não encontrado") };
                (a.root_pid, a.name.clone())
            }
        };
        sel.push(AudioSelection { pid, name, mode: LoopbackMode::Include, gain: 1.0 });
    }

    let key = identity::default_identity(profile.as_deref())?;
    let ep = arca_net::bind(key, vec![ALPN_MEDIA.to_vec()]).await?;
    let (media, mut events) = MediaHost::new(ep.id(), true);
    media.set_max_direct(max_direct);
    // CLI de teste: qualquer um com o ID entra (ou use --ask para exigir aprovação).
    media.set_policy(if ask { JoinPolicy::AskAll } else { JoinPolicy::Open });
    let serve = {
        let (m, ep) = (media.clone(), ep.clone());
        tokio::spawn(async move { m.serve(ep).await })
    };
    let cfg = HostConfig {
        title: target.label(),
        video: VideoSettings { target, codec: codec.into(), max_height: height, fps, bitrate_kbps: bitrate, show_cursor: true, learned_modes },
        audio: sel,
    };
    let session = tokio::task::block_in_place(|| HostSession::start(cfg, media.clone()))?;
    println!("TRANSMITINDO — ID: {}", ep.id());
    let deadline = (secs > 0).then(|| tokio::time::Instant::now() + Duration::from_secs(secs));
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            ev = events.recv() => if let Some(ev) = ev {
                println!("{ev:?}");
                // --ask: aprova automaticamente quem tiver "ok" no nome (teste do fluxo de aprovação).
                if let HostEvent::JoinRequest(r) = &ev { media.respond(r.id, r.name.contains("ok")); }
            },
            _ = tick.tick() => {
                let s = session.stats();
                let viewers: Vec<String> = media.viewer_stats().iter().map(|v| format!("{}({} rtt={:.1}ms {}kbps drop={})", v.name, if v.direct {"P2P"} else {"RELAY"}, v.rtt_ms, v.received_kbps, v.dropped_frames)).collect();
                println!("{}x{} {:.0}fps (fonte {:.0}) {} kbps enc={:.1}ms kf={} modo={} áudio={:?} | {}", s.width, s.height, s.fps, s.source_fps, s.kbps, s.encode_ms, s.keyframes, s.encoder_mode,
                    s.audio_peaks.iter().map(|(n,p)| format!("{n}:{p:.2}")).collect::<Vec<_>>(), viewers.join(" "));
                if deadline.is_some_and(|d| tokio::time::Instant::now() >= d) { break; }
            }
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    drop(session);
    tokio::time::sleep(Duration::from_millis(300)).await;
    serve.abort();
    ep.close().await;
    Ok(())
}

struct FileSink {
    file: Option<std::io::BufWriter<std::fs::File>>,
    path: Option<PathBuf>,
    frames: u64,
    keyframes: u64,
}

impl VideoSink for FileSink {
    fn info(&mut self, info: &Control) {
        println!("info: {info:?}");
        if let (Some(path), Control::StreamInfo { video: Some(v), .. }) = (&self.path, info) {
            if self.file.is_none() {
                let mut f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
                let c = match v.codec { Codec::H264 => 0u8, Codec::Hevc => 1, Codec::Av1 => 2 };
                f.write_all(b"ARCV").unwrap();
                f.write_all(&[c]).unwrap();
                f.write_all(&(v.width as u16).to_le_bytes()).unwrap();
                f.write_all(&(v.height as u16).to_le_bytes()).unwrap();
                f.write_all(&[v.fps as u8]).unwrap();
                self.file = Some(f);
            }
        }
    }
    fn frame(&mut self, h: &VideoHeader, data: &Bytes) {
        self.frames += 1;
        self.keyframes += h.keyframe as u64;
        if let Some(f) = &mut self.file {
            let _ = f.write_all(&(data.len() as u32).to_le_bytes());
            let _ = f.write_all(&[h.keyframe as u8]);
            let _ = f.write_all(&(h.pts_us * 10).to_le_bytes());
            let _ = f.write_all(data);
        }
    }
    fn pending(&mut self) {
        println!("aguardando o host aprovar…");
    }
    fn roster(&mut self, members: &[arca_proto::Member]) {
        println!("sala: {:?}", members.iter().map(|m| (m.name.as_str(), m.via.is_some())).collect::<Vec<_>>());
    }
    fn ended(&mut self, reason: &str) {
        println!("fim: {reason}");
        if let Some(f) = &mut self.file {
            let _ = f.flush();
        }
    }
}

async fn watch(host: String, profile: Option<String>, secs: u64, out: Option<PathBuf>, relay_slots: usize, layer: u8) -> Result<()> {
    let key = identity::default_identity(profile.as_deref())?;
    let ep = arca_net::bind(key, vec![ALPN_MEDIA.to_vec()]).await?;
    let host: iroh::EndpointId = host.parse()?;
    let sink = FileSink { file: None, path: out, frames: 0, keyframes: 0 };
    let relay = (relay_slots > 0).then(|| {
        let (r, _events) = MediaHost::new(ep.id(), false);
        r.set_max_direct(relay_slots);
        r
    });
    let serve = relay.clone().map(|r| {
        let ep = ep.clone();
        tokio::spawn(async move { r.serve(ep).await })
    });
    let name = profile.clone().unwrap_or_else(|| "cli".into());
    let opts = WatchOptions {
        name,
        color: "#8A8F98".into(),
        layer,
        decoders: vec![Codec::H264, Codec::Hevc, Codec::Av1],
    };
    let session = ViewerSession::start(&ep, host, opts, sink, relay).await?;
    let mut lat = Vec::new();
    for _ in 0..secs {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let s = session.stats();
        println!(
            "{}{} rtt={:.1}ms {:.0}fps {}kbps | vídeo captura→chegada={:.1}ms (+{:.0} ms de folga) | buffer áudio={:.0}ms perdas={} | repassando p/ {}",
            if s.via_relay { "VIA-ESPECTADOR " } else { "DO-HOST " },
            if s.direct { "P2P" } else { "RELAY" }, s.rtt_ms, s.fps, s.kbps, s.video_latency_ms, s.smooth_ms, s.audio_buffer_ms, s.audio_lost, s.relaying_to
        );
        if s.fps > 0.0 {
            lat.push(s.video_latency_ms);
        }
        if s.ended.is_some() || session.is_finished() {
            break;
        }
    }
    drop(session);
    if let Some(s) = serve {
        s.abort();
    }
    ep.close().await;
    if !lat.is_empty() {
        println!("latência média de vídeo (captura→chegada): {:.1} ms", lat.iter().sum::<f32>() / lat.len() as f32);
    }
    Ok(())
}
