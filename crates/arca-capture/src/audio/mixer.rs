//! Mixer com clock próprio: junta N fontes em frames de 20 ms, prontos para o Opus.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
/// Amostras por canal em um frame de 20 ms.
pub const FRAME_SAMPLES: usize = 960;
const FRAME_LEN: usize = FRAME_SAMPLES * CHANNELS;
/// Uma fonte só começa a ser consumida com 2 frames (40 ms) em buffer, para absorver jitter.
const PRIME_LEN: usize = FRAME_LEN * 2;
/// Acima do alvo + 80 ms de buffer (drift de clock), descarta até voltar ao alvo.
const MAX_OVER: usize = FRAME_LEN * 4;
const MAX_LEN: usize = PRIME_LEN + MAX_OVER;

/// Buffer de uma fonte de áudio (escrito pela captura, lido pelo mixer).
pub struct SourceBuffer {
    pub label: String,
    queue: Mutex<VecDeque<f32>>,
    gain_bits: AtomicU32,
    primed: AtomicBool,
    peak_bits: AtomicU32,
    /// Quanto manter em buffer (amostras intercaladas).
    target: AtomicUsize,
    /// Reprodução: acerta diferenças pequenas tocando 2 % mais rápido ou devagar, em vez de cortar.
    elastic: AtomicBool,
}

impl SourceBuffer {
    pub fn new(label: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            label: label.into(),
            queue: Mutex::new(VecDeque::with_capacity(MAX_LEN * 2)),
            gain_bits: AtomicU32::new(1.0f32.to_bits()),
            primed: AtomicBool::new(false),
            peak_bits: AtomicU32::new(0),
            target: AtomicUsize::new(PRIME_LEN),
            elastic: AtomicBool::new(false),
        })
    }

    /// Atraso de reprodução do áudio (acompanha o do vídeo). Liga o modo elástico.
    pub fn set_delay(&self, delay: Duration) {
        let samples = (delay.as_millis() as usize * SAMPLE_RATE as usize / 1000 * CHANNELS).max(PRIME_LEN);
        self.target.store(samples, Ordering::Relaxed);
        self.elastic.store(true, Ordering::Relaxed);
    }

    pub fn set_gain(&self, gain: f32) {
        self.gain_bits.store(gain.clamp(0.0, 4.0).to_bits(), Ordering::Relaxed);
    }

    pub fn gain(&self) -> f32 {
        f32::from_bits(self.gain_bits.load(Ordering::Relaxed))
    }

    /// Pico do último frame mixado (pós-ganho), para medidores na UI.
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.peak_bits.load(Ordering::Relaxed))
    }

    pub fn push(&self, samples: &[f32]) {
        let mut q = self.queue.lock().unwrap();
        q.extend(samples.iter().copied());
        self.trim(&mut q);
    }

    pub fn push_silence(&self, samples: usize) {
        let mut q = self.queue.lock().unwrap();
        q.extend(std::iter::repeat_n(0.0, samples));
        self.trim(&mut q);
    }

    fn trim(&self, q: &mut VecDeque<f32>) {
        let target = self.target.load(Ordering::Relaxed);
        // O modo elástico encolhe tocando mais rápido; só corta se passar muito (ex.: depois de uma queda).
        let over = if self.elastic.load(Ordering::Relaxed) { MAX_OVER * 3 } else { MAX_OVER };
        if q.len() > target + over {
            let excess = q.len() - target;
            q.drain(..excess - excess % CHANNELS);
        }
    }

    /// Amostras (intercaladas) em buffer agora.
    pub fn buffered(&self) -> usize {
        self.queue.lock().unwrap().len()
    }

    /// Lê até `out.len()` amostras (o resto fica como está). Respeita o priming, então
    /// funciona como jitter buffer simples para a reprodução.
    pub fn read_into(&self, out: &mut [f32]) -> f32 {
        self.mix_into(out)
    }

    /// Soma um frame desta fonte em `out`. Retorna o pico.
    fn mix_into(&self, out: &mut [f32]) -> f32 {
        let gain = self.gain();
        let mut q = self.queue.lock().unwrap();
        if !self.primed.load(Ordering::Relaxed) {
            if q.len() < self.target.load(Ordering::Relaxed) {
                return 0.0;
            }
            self.primed.store(true, Ordering::Relaxed);
        }
        if self.elastic.load(Ordering::Relaxed) && q.len() > out.len() + out.len() / 25 {
            let target = self.target.load(Ordering::Relaxed);
            let frames = out.len() / CHANNELS;
            let shift = (frames / 50).max(1);
            let take = if q.len() > target + FRAME_LEN * 2 {
                frames + shift
            } else if q.len() + FRAME_LEN * 2 < target {
                frames - shift
            } else {
                frames
            };
            if take != frames {
                let step = take as f32 / frames as f32;
                let mut peak = 0.0f32;
                for f in 0..frames {
                    let pos = f as f32 * step;
                    let (i, t) = (pos as usize, pos.fract());
                    for c in 0..CHANNELS {
                        let (a, b) = (q[i * CHANNELS + c], q[(i + 1) * CHANNELS + c]);
                        let v = (a + (b - a) * t) * gain;
                        peak = peak.max(v.abs());
                        out[f * CHANNELS + c] += v;
                    }
                }
                q.drain(..take * CHANNELS);
                return peak;
            }
        }
        let n = q.len().min(out.len());
        if n < out.len() {
            // Underrun: usa o que tem e volta a esperar o buffer encher.
            self.primed.store(false, Ordering::Relaxed);
        }
        let mut peak = 0.0f32;
        for (o, s) in out.iter_mut().zip(q.drain(..n)) {
            let v = s * gain;
            peak = peak.max(v.abs());
            *o += v;
        }
        peak
    }
}

/// Um frame mixado de 20 ms (interleaved estéreo f32).
pub struct MixedFrame<'a> {
    pub samples: &'a [f32],
    /// Índice sequencial do frame (frames de 20 ms desde o início).
    pub index: u64,
    pub captured_at: Instant,
}

/// Fontes que podem entrar e sair com o mixer rodando.
pub type SharedSources = Arc<Mutex<Vec<Arc<SourceBuffer>>>>;

pub struct AudioMixer {
    sources: SharedSources,
}

impl AudioMixer {
    pub fn new(sources: Vec<Arc<SourceBuffer>>) -> Self {
        Self::shared(Arc::new(Mutex::new(sources)))
    }

    pub fn shared(sources: SharedSources) -> Self {
        Self { sources }
    }

    /// Roda o mixer na thread atual até `on_frame` devolver `false`.
    pub fn run(&self, mut on_frame: impl FnMut(MixedFrame<'_>) -> bool) {
        let period = Duration::from_millis(20);
        let start = Instant::now();
        let mut buf = vec![0.0f32; FRAME_LEN];
        let mut index = 0u64;
        loop {
            let deadline = start + period * (index as u32 + 1);
            let now = Instant::now();
            if deadline > now {
                std::thread::sleep(deadline - now);
            }
            buf.iter_mut().for_each(|s| *s = 0.0);
            let sources = self.sources.lock().unwrap().clone();
            for src in &sources {
                let p = src.mix_into(&mut buf);
                src.peak_bits.store(p.to_bits(), Ordering::Relaxed);
            }
            soft_limit(&mut buf);
            if !on_frame(MixedFrame { samples: &buf, index, captured_at: deadline }) {
                break;
            }
            index += 1;
        }
    }
}

/// Limitador suave: linear até 0.8, comprime acima, nunca passa de 1.0.
fn soft_limit(buf: &mut [f32]) {
    const T: f32 = 0.8;
    for s in buf {
        let a = s.abs();
        if a > T {
            let over = (a - T) / (1.0 - T);
            let c = T + (1.0 - T) * (over / (1.0 + over));
            *s = c.copysign(*s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primes_before_consuming() {
        let src = SourceBuffer::new("t");
        src.push(&vec![0.5; FRAME_LEN]);
        let mut out = vec![0.0; FRAME_LEN];
        assert_eq!(src.mix_into(&mut out), 0.0, "não deve consumir antes de 2 frames");
        src.push(&vec![0.5; FRAME_LEN]);
        out.fill(0.0);
        assert!((src.mix_into(&mut out) - 0.5).abs() < 1e-6);
        assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-6));
    }

    #[test]
    fn bounds_latency_on_drift() {
        let src = SourceBuffer::new("t");
        src.push(&vec![0.1; MAX_LEN + FRAME_LEN]);
        assert!(src.queue.lock().unwrap().len() <= MAX_LEN);
    }

    #[test]
    fn elastic_playback_converges_to_the_target_without_cutting() {
        let src = SourceBuffer::new("t");
        src.set_delay(Duration::from_millis(300));
        let target = src.target.load(Ordering::Relaxed);
        let frame = vec![0.25f32; FRAME_LEN];
        while src.buffered() < target {
            src.push(&frame);
        }
        let mut out = vec![0.0; FRAME_LEN];
        // O alvo cai para 100 ms: o buffer encolhe aos poucos, sem silêncio nem salto.
        src.set_delay(Duration::from_millis(100));
        for _ in 0..1000 {
            src.push(&frame);
            out.fill(0.0);
            src.read_into(&mut out);
            assert!(out.iter().all(|s| (s - 0.25).abs() < 1e-5));
        }
        let ms = src.buffered() / CHANNELS / 48;
        assert!((80..=160).contains(&ms), "{ms} ms");
    }

    #[test]
    fn limiter_never_clips() {
        let mut b = vec![3.0, -3.0, 0.5];
        soft_limit(&mut b);
        assert!(b[0] < 1.0 && b[1] > -1.0);
        assert_eq!(b[2], 0.5);
    }
}
