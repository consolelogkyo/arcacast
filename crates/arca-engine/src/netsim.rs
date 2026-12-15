//! Simulador de rede ruim (só em testes): um proxy UDP com atraso, variação, perda e banda limitada
//! entre um `MediaHost` e um `MediaViewer` de verdade, com o ABR de verdade no meio.
//!
//! Serve para medir se a transmissão fica lisa antes e depois de mexer na rede:
//! `cargo test -p arca-engine --release netsim -- --ignored --nocapture --test-threads=1`
//!
//! O iroh troca sozinho para o caminho direto mais rápido, o que pularia o proxy. Por isso quem
//! transmite só tem IPv6 e quem assiste só tem IPv4: o único caminho possível é o proxy.

use std::collections::VecDeque;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arca_net::media::{now_us, JoinOptions, JoinPolicy, MediaEvent, MediaHost, MediaViewer, VideoPacket};
use arca_net::playout::Playout;
use arca_proto::{AudioHeader, Codec, Control, VideoHeader, VideoInfo, ALPN_MEDIA, LAYER_ECONOMY, LAYER_MEDIUM, LAYER_ORIGINAL};
use iroh::address_lookup::memory::MemoryLookup;
use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, RelayMode, SecretKey};

use crate::host::AbrController;

#[derive(Clone, Copy)]
pub struct Link {
    /// Atraso de ida (o RTT é o dobro).
    delay_ms: f64,
    jitter_ms: f64,
    loss: f64,
    mbps: f64,
    /// Fila do roteador: acima disso o pacote é descartado.
    queue_ms: f64,
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Proxy {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    link: Arc<Mutex<Link>>,
}

impl Proxy {
    fn start(server: SocketAddr, link: Link) -> Self {
        let sock = |a: &str| {
            let a: SocketAddr = a.parse().unwrap();
            let s = socket2::Socket::new(socket2::Domain::for_address(a), socket2::Type::DGRAM, None).unwrap();
            s.set_recv_buffer_size(8 << 20).unwrap();
            s.set_send_buffer_size(8 << 20).unwrap();
            s.bind(&a.into()).unwrap();
            UdpSocket::from(s)
        };
        let (front, back) = (sock("127.0.0.1:0"), sock("[::1]:0"));
        let addr = front.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let link = Arc::new(Mutex::new(link));
        let client: Arc<Mutex<Option<SocketAddr>>> = Arc::default();
        for up in [true, false] {
            let (rx, tx) = if up { (&front, &back) } else { (&back, &front) };
            let (rx, tx) = (rx.try_clone().unwrap(), tx.try_clone().unwrap());
            rx.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
            let q: Arc<Mutex<VecDeque<(Instant, Vec<u8>)>>> = Arc::default();
            let (q2, stop2, client2, link2) = (q.clone(), stop.clone(), client.clone(), link.clone());
            std::thread::spawn(move || {
                let mut rng = Rng(if up { 0x9E37_79B9_7F4A_7C15 } else { 0xD1B5_4A32_D192_ED03 });
                let mut free_at = Instant::now();
                let mut last_out = Instant::now();
                // A variação muda devagar (como Wi-Fi disputando o canal), não a cada pacote.
                let (mut jitter, mut jitter_until) = (0.0, Instant::now());
                let mut buf = vec![0u8; 65536];
                while !stop2.load(Ordering::Relaxed) {
                    let Ok((n, from)) = rx.recv_from(&mut buf) else { continue };
                    if up {
                        *client2.lock().unwrap() = Some(from);
                    }
                    let l = *link2.lock().unwrap();
                    let now = Instant::now();
                    if now >= jitter_until {
                        jitter = rng.next().powi(3) * l.jitter_ms;
                        jitter_until = now + Duration::from_millis(40 + (rng.next() * 80.0) as u64);
                    }
                    free_at = free_at.max(now);
                    if rng.next() < l.loss || (free_at - now).as_secs_f64() * 1000.0 > l.queue_ms {
                        continue;
                    }
                    free_at += Duration::from_secs_f64(n as f64 * 8.0 / (l.mbps * 1e6));
                    last_out = last_out.max(free_at + Duration::from_secs_f64((l.delay_ms + jitter) / 1000.0));
                    q2.lock().unwrap().push_back((last_out, buf[..n].to_vec()));
                }
            });
            let (stop3, client3) = (stop.clone(), client.clone());
            std::thread::spawn(move || {
                while !stop3.load(Ordering::Relaxed) {
                    let next = {
                        let mut q = q.lock().unwrap();
                        if q.front().is_some_and(|(t, _)| *t <= Instant::now()) { q.pop_front() } else { None }
                    };
                    let Some((_, data)) = next else {
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    };
                    let to = if up { Some(server) } else { *client3.lock().unwrap() };
                    if let Some(to) = to {
                        let _ = tx.send_to(&data, to);
                    }
                }
            });
        }
        Self { addr, stop, link }
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

async fn endpoint(bind: &str, lookup: MemoryLookup) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(SecretKey::generate())
        .alpns(vec![ALPN_MEDIA.to_vec()])
        .transport_config(arca_net::transport_config())
        .relay_mode(RelayMode::Disabled)
        .address_lookup(lookup)
        .clear_ip_transports()
        .bind_addr(bind)
        .unwrap()
        .bind()
        .await
        .unwrap()
}

fn info(layer: u8, kbps: u32) -> Control {
    let h = [1080, 480, 720][layer as usize];
    Control::StreamInfo {
        video: Some(VideoInfo { codec: Codec::H264, width: h * 16 / 9, height: h, fps: 60, bitrate_kbps: kbps, encoder: "sim".into() }),
        audio: None,
        title: "sim".into(),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Arrival {
    /// Segundos desde o início da medição.
    at: f64,
    pts: f64,
}

/// O que a pessoa vê: (parte do tempo com a imagem parada, maior parada em s, quadros mostrados por s).
fn smoothness(shown: &[f64], total: f64) -> (f64, f64, f64) {
    let (mut frozen, mut worst, mut prev) = (0.0, 0.0f64, 0.0);
    for &t in shown.iter().chain(std::iter::once(&total)) {
        let gap = t - prev;
        // Até 100 ms entre quadros ainda passa por movimento; acima disso dá para ver travar.
        if gap > 0.1 {
            frozen += gap - 0.016;
        }
        worst = worst.max(gap);
        prev = t;
    }
    (frozen / total * 100.0, worst, shown.len() as f64 / total)
}

/// Transmite `secs` segundos de vídeo falso (tamanhos de um 1080p60 real) por `link` e devolve as chegadas.
async fn run(name: &str, link: Link, secs: u64, change: Option<(u64, u64, Link)>) -> (Vec<Arrival>, f64) {
    const TARGET: u32 = 8000;
    let ep_h = endpoint("[::1]:0", MemoryLookup::new()).await;
    let server = ep_h.bound_sockets()[0];
    let proxy = Proxy::start(server, link);
    let lookup = MemoryLookup::new();
    lookup.add_endpoint_info(EndpointAddr::new(ep_h.id()).with_ip_addr(proxy.addr));
    let ep_v = endpoint("127.0.0.1:0", lookup).await;

    let (host, _ev) = MediaHost::new(ep_h.id(), true);
    host.set_policy(JoinPolicy::Open);
    host.set_medium_available(true);
    for (l, k) in [(LAYER_ORIGINAL, TARGET), (LAYER_ECONOMY, 1200), (LAYER_MEDIUM, 3600)] {
        host.set_info(l, info(l, k));
    }
    let srv = tokio::spawn({
        let (h, ep) = (host.clone(), ep_h.clone());
        async move { h.serve(ep).await }
    });

    let opts = JoinOptions { name: "sim".into(), color: "#fff".into(), decoders: vec![Codec::H264], relay_slots: 0, layer: 0 };
    let (viewer, mut rx, _) = MediaViewer::connect(&ep_v, ep_h.id(), Vec::new(), opts, &mut || {}).await.unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let encoder = std::thread::spawn({
        let (host, stop) = (host.clone(), stop.clone());
        move || {
            let mut abr = AbrController::new(TARGET);
            let mut kbps = TARGET;
            let mut seqs = [0u64; 3];
            let (t0, mut tick) = (Instant::now(), 0u64);
            let mut abr_at = Instant::now();
            let mut audio_seq = 0u32;
            while !stop.load(Ordering::Relaxed) {
                let due = t0 + Duration::from_micros(tick * 16_667);
                if let Some(d) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(d);
                }
                for l in [LAYER_ORIGINAL, LAYER_ECONOMY, LAYER_MEDIUM] {
                    if l != LAYER_ORIGINAL && !host.wants_layer(l) {
                        continue;
                    }
                    let (rate, fps) = match l {
                        LAYER_ORIGINAL => (kbps, 60),
                        LAYER_MEDIUM => (abr.medium_kbps(), 60),
                        _ => (abr.economy_kbps(), 30),
                    };
                    if fps == 30 && tick % 2 == 1 {
                        continue;
                    }
                    let seq = &mut seqs[l as usize];
                    let key = host.take_keyframe_request(l) || *seq % (fps * 3) == 0;
                    let avg = rate as usize * 1000 / 8 / fps as usize;
                    let size = if key { avg * 8 } else { avg * 9 / 10 };
                    let h = VideoHeader { seq: *seq, pts_us: now_us(), keyframe: key, layer: l };
                    *seq += 1;
                    host.send_video(&VideoPacket::new(h, &vec![7u8; size]));
                }
                if tick % 6 < 5 && tick % 6 != 2 {
                    host.send_audio(AudioHeader { seq: audio_seq, pts_us: now_us() }, &[3u8; 320]);
                    audio_seq += 1;
                }
                tick += 1;
                if tick % 6 == 0 && host.any_stuck() {
                    kbps = abr.relieve(TARGET, &host);
                }
                if abr_at.elapsed() >= Duration::from_secs(1) {
                    abr_at = Instant::now();
                    kbps = abr.update(TARGET, &host);
                }
            }
        }
    });

    let recv_bytes = AtomicU64::new(0);
    let mut out: Vec<Arrival> = Vec::new();
    let mut layers = [0usize; 3];
    let (t0, t0_us) = (Instant::now(), now_us());
    let end = t0 + Duration::from_secs(secs);
    let (mut frames, mut report) = (0u32, tokio::time::interval(Duration::from_secs(1)));
    let mut timeline = String::new();
    let mut ended = None;
    while Instant::now() < end {
        tokio::select! {
            ev = rx.recv() => match ev {
                Some(MediaEvent::Video { header, data }) => {
                    frames += 1;
                    recv_bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
                    layers[header.layer as usize] += 1;
                    out.push(Arrival { at: t0.elapsed().as_secs_f64(), pts: (header.pts_us - t0_us) as f64 / 1e6 });
                }
                Some(MediaEvent::Ended(r)) => { ended = Some(r); break }
                Some(_) => {}
                None => break,
            },
            _ = report.tick() => {
                let kbps = (recv_bytes.swap(0, Ordering::Relaxed) * 8 / 1000) as u32;
                let layer = host.viewer_stats().first().map(|v| v.layer);
                timeline.push_str(&format!(" {frames}{}", match layer { Some(LAYER_ORIGINAL) => "", Some(LAYER_MEDIUM) => "m", Some(_) => "e", None => "?" }));
                let _ = viewer.send(Control::ReceiverReport { received_kbps: kbps, video_frames: frames, late_frames: 0, audio_lost: 0, audio_recv: 0 });
                frames = 0;
                if let Some((from, to, l)) = change {
                    let s = t0.elapsed().as_secs();
                    *proxy.link.lock().unwrap() = if (from..to).contains(&s) { l } else { link };
                }
            }
        }
    }
    let total = t0.elapsed().as_secs_f64();
    stop.store(true, Ordering::Relaxed);
    encoder.join().unwrap();
    viewer.close();
    srv.abort();
    let raw: Vec<f64> = out.iter().map(|a| a.at).collect();
    let (frozen, worst, fps) = smoothness(&raw, total);
    let lat = out.iter().map(|a| a.at - a.pts).sum::<f64>() / out.len().max(1) as f64;
    let mut text = format!("\n== {name}: chegada: parada {frozen:.1}% · maior {worst:.2}s · {fps:.0} fps · atraso médio {:.0} ms · camadas {layers:?} {ended:?}", lat * 1000.0);
    text.push_str(&format!("\n   por segundo:{timeline}"));
    // O que aparece na tela, já com o relógio de reprodução.
    let mut p = Playout::default();
    let (mut shown, mut prev, mut delay) = (Vec::new(), 0.0f64, Vec::new());
    for a in &out {
        let due = p.arrive((a.at * 1e6) as i64 + t0_us, (a.pts * 1e6) as i64 + t0_us) - t0_us;
        prev = prev.max(due as f64 / 1e6).max(a.at);
        shown.push(prev);
        delay.push(prev - a.pts);
    }
    let (frozen, worst, fps) = smoothness(&shown, total);
    // Depois de 6 s: tira a entrada da conta.
    let settled: Vec<f64> = shown.iter().filter(|t| **t > 6.0).map(|t| t - 6.0).collect();
    let after = smoothness(&settled, (total - 6.0).max(1.0));
    let avg = delay.iter().sum::<f64>() / delay.len().max(1) as f64;
    println!("{text}\n   NA TELA: parada {frozen:.1}% · maior {worst:.2}s · {fps:.0} fps · atraso {:.0} ms | após 6 s: parada {:.1}% · maior {:.2}s", avg * 1000.0, after.0, after.1);
    ep_v.close().await;
    ep_h.close().await;
    (out, total)
}

const GOOD: Link = Link { delay_ms: 8.0, jitter_ms: 3.0, loss: 0.0, mbps: 100.0, queue_ms: 100.0 };
const HIGH_PING: Link = Link { delay_ms: 122.0, jitter_ms: 30.0, loss: 0.01, mbps: 30.0, queue_ms: 200.0 };
const BAD_WIFI: Link = Link { delay_ms: 20.0, jitter_ms: 90.0, loss: 0.02, mbps: 15.0, queue_ms: 200.0 };
const SLOW: Link = Link { delay_ms: 30.0, jitter_ms: 10.0, loss: 0.002, mbps: 3.0, queue_ms: 300.0 };
const VERY_SLOW: Link = Link { delay_ms: 60.0, jitter_ms: 20.0, loss: 0.005, mbps: 1.2, queue_ms: 400.0 };

macro_rules! link_test {
    ($($name:ident: $title:expr, $link:expr, $secs:expr, $change:expr;)*) => { $(
        #[tokio::test(flavor = "multi_thread")]
        #[ignore = "mede ~40 s de vídeo em tempo real"]
        async fn $name() {
            run($title, $link, $secs, $change).await;
        }
    )* };
}

link_test! {
    good: "rede boa", GOOD, 25, None;
    high_ping: "ping alto (245 ms, 1% de perda)", HIGH_PING, 40, None;
    bad_wifi: "wi-fi ruim (90 ms de variação, 2% de perda)", BAD_WIFI, 40, None;
    slow: "internet fraca (3 Mbps)", SLOW, 40, None;
    very_slow: "internet muito fraca (1,2 Mbps)", VERY_SLOW, 40, None;
    drop_and_recover: "cai para 3 Mbps aos 10 s e volta aos 25 s", GOOD, 45, Some((10, 25, SLOW));
}
