//! Controle de congestionamento para vídeo ao vivo.
//!
//! O CUBIC (padrão do QUIC) entende qualquer pacote perdido como fila cheia e corta a velocidade; com
//! ping alto leva segundos para voltar. Wi-Fi e rotas longas perdem 1 a 3 % dos pacotes sem estarem
//! cheios, então um espectador com 30 Mbps de internet recebia menos de 1 Mbps e só via tela parada.
//!
//! Aqui quem manda é o que a rede entrega de fato, medido a cada ida e volta:
//! - fila crescendo (RTT bem acima do mínimo) ou perda pesada → recua para o que foi entregue;
//! - janela no limite sem esses sinais → cresce.
//!
//! A quantidade de vídeo já é ajustada pelo ABR do host; este controle só evita encher a fila do roteador.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use noq_proto::congestion::{Controller, ControllerFactory, ControllerMetrics};
use noq_proto::RttEstimator;

/// Perda numa ida e volta a partir da qual a rede está mesmo cheia.
const HEAVY_LOSS: f64 = 0.10;
/// Fila tolerada acima do RTT mínimo (Wi-Fi varia dezenas de ms sem estar cheio).
const QUEUE_LIMIT: Duration = Duration::from_millis(100);
const INITIAL_PACKETS: u64 = 32;
const MIN_PACKETS: u64 = 16;
const MAX_WINDOW: u64 = 8 << 20;
/// Por quanto tempo o menor RTT visto vale (depois disso a rota pode ter mudado).
const BASE_RTT_WINDOW: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Default)]
pub struct LiveConfig;

impl ControllerFactory for LiveConfig {
    fn build(self: Arc<Self>, now: Instant, current_mtu: u16) -> Box<dyn Controller> {
        Box::new(Live::new(now, current_mtu))
    }
}

#[derive(Debug, Clone)]
struct Live {
    mtu: u64,
    window: u64,
    startup: bool,
    /// Ida e volta em medição.
    round_start: Instant,
    round_min_rtt: Duration,
    acked: u64,
    lost: u64,
    limited: bool,
    /// Menores RTTs recentes, para saber quanto do RTT atual é fila.
    base: VecDeque<(Instant, Duration)>,
    /// Maior entrega (bytes por segundo) das últimas idas e voltas.
    rates: VecDeque<f64>,
    srtt: Duration,
}

impl Live {
    fn new(now: Instant, mtu: u16) -> Self {
        let mtu = mtu as u64;
        Self {
            mtu,
            window: INITIAL_PACKETS * mtu,
            startup: true,
            round_start: now,
            round_min_rtt: Duration::MAX,
            acked: 0,
            lost: 0,
            limited: false,
            base: VecDeque::new(),
            rates: VecDeque::new(),
            srtt: Duration::from_millis(100),
        }
    }

    fn base_rtt(&self) -> Duration {
        self.base.iter().map(|(_, r)| *r).min().unwrap_or(self.srtt)
    }

    fn rate(&self) -> f64 {
        self.rates.iter().copied().fold(0.0, f64::max)
    }

    fn end_round(&mut self, now: Instant) {
        let el = (now - self.round_start).as_secs_f64().max(0.001);
        self.rates.push_back(self.acked as f64 / el);
        if self.rates.len() > 8 {
            self.rates.pop_front();
        }
        if self.round_min_rtt < Duration::MAX {
            self.base.retain(|(t, _)| now - *t < BASE_RTT_WINDOW);
            self.base.push_back((now, self.round_min_rtt));
        }
        let base = self.base_rtt();
        let queue = self.round_min_rtt.saturating_sub(base);
        let loss = self.lost as f64 / (self.lost + self.acked).max(1) as f64;
        let queued = self.round_min_rtt < Duration::MAX && queue > QUEUE_LIMIT.max(base / 2);
        if queued || (loss > HEAVY_LOSS && self.lost > 4 * self.mtu) {
            self.startup = false;
            // O que a rede entregou nesta volta cabe nela; o resto estava na fila.
            let delivered = (self.acked as f64 / el * base.as_secs_f64()) as u64;
            self.window = (self.window * 8 / 10).max(delivered);
        } else if self.limited {
            self.window += if self.startup { self.window } else { self.window / 4 };
        }
        self.window = self.window.clamp(MIN_PACKETS * self.mtu, MAX_WINDOW);
        self.round_start = now;
        self.round_min_rtt = Duration::MAX;
        (self.acked, self.lost, self.limited) = (0, 0, false);
    }
}

impl Controller for Live {
    fn on_cwnd_limited(&mut self) {
        self.limited = true;
    }

    fn on_ack(&mut self, now: Instant, sent: Instant, bytes: u64, _pn: u64, app_limited: bool, rtt: &RttEstimator) {
        self.acked += bytes;
        self.limited |= !app_limited;
        self.srtt = rtt.get();
        self.round_min_rtt = self.round_min_rtt.min(now.saturating_duration_since(sent));
    }

    fn on_end_acks(&mut self, now: Instant, _in_flight: u64, _app_limited: bool, _largest: Option<u64>) {
        if now.saturating_duration_since(self.round_start) >= self.srtt.max(Duration::from_millis(20)) {
            self.end_round(now);
        }
    }

    fn on_congestion_event(&mut self, _now: Instant, _sent: Instant, persistent: bool, _ecn: bool, lost: u64, _pn: u64) {
        self.lost += lost;
        if persistent {
            // Nada passou por vários RTTs: recomeça pequeno e cresce rápido quando a rede voltar.
            self.window = INITIAL_PACKETS * self.mtu;
            self.startup = true;
        }
    }

    fn on_mtu_update(&mut self, new_mtu: u16) {
        self.mtu = new_mtu as u64;
        self.window = self.window.max(MIN_PACKETS * self.mtu);
    }

    fn window(&self) -> u64 {
        self.window
    }

    fn metrics(&self) -> ControllerMetrics {
        let mut m = ControllerMetrics::default();
        m.congestion_window = self.window;
        m.bandwidth_estimate = Some((self.rate() * 8.0) as u64);
        m
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(self.clone())
    }

    fn initial_window(&self) -> u64 {
        INITIAL_PACKETS * self.mtu
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}
