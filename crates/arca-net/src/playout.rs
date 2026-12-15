//! Relógio de reprodução do espectador: decide quando mostrar cada quadro.
//!
//! Sem ele, cada quadro era mostrado no instante em que chegava, então toda variação da internet virava
//! travadinha na tela. Aqui a reprodução ganha só o atraso que a conexão precisa: com rede boa fica em
//! poucos milissegundos; com ping alto ou Wi-Fi instável cresce (até `MAX_DELAY`) e depois encolhe devagar.

use std::time::Duration;

/// Maior atraso extra aceito. Acima disso a rede não dá conta da qualidade e quem resolve é o ABR.
pub const MAX_DELAY: Duration = Duration::from_millis(1500);
/// Folga que sobra depois de encolher o atraso.
const KEEP_SLACK_US: i64 = 12_000;
/// Só encolhe se a folga existiu durante esta janela inteira.
const WINDOW_US: i64 = 6_000_000;
/// Quanto o atraso encolhe por quadro: 1/20 do intervalo (o vídeo corre 5 % mais rápido, imperceptível).
const DRAIN_DIV: i64 = 20;
/// Saltos maiores que isto são o relógio do PC mudando, não a rede.
const CLOCK_JUMP_US: i64 = 10_000_000;
/// Atraso a partir do qual um quadro conta como travada sentida (vai no relatório para o host).
const LATE_US: i64 = 30_000;

#[derive(Debug, Default)]
pub struct Playout {
    /// Instante de exibição = `pts + offset` (no relógio local).
    offset: Option<i64>,
    /// Menor trânsito visto na janela atual e na anterior (chão da conexão).
    base: [i64; 2],
    min_slack: i64,
    window_start: i64,
    drain: i64,
    last_pts: i64,
    late: u32,
}

impl Playout {
    /// Registra a chegada de um quadro e devolve o instante (no relógio de `now_us`) em que deve aparecer.
    pub fn arrive(&mut self, now_us: i64, pts_us: i64) -> i64 {
        let transit = now_us - pts_us;
        let offset = match self.offset {
            Some(o) if (transit - o).abs() < CLOCK_JUMP_US => o,
            _ => {
                *self = Self { offset: Some(transit), base: [transit; 2], min_slack: i64::MAX, window_start: now_us, last_pts: pts_us, ..Self::default() };
                return now_us;
            }
        };
        self.base[0] = self.base[0].min(transit);
        let mut next = offset;
        if transit > offset {
            // Chegou depois da hora: o atraso cresce na mesma medida (mais uma folga), e os próximos
            // quadros voltam a sair no ritmo certo em vez de aparecerem todos de uma vez.
            let late = transit - offset;
            if late > LATE_US {
                self.late += 1;
            }
            next = transit + (late / 2).min(40_000);
            self.drain = 0;
            self.min_slack = 0;
        } else {
            self.min_slack = self.min_slack.min(offset - transit);
            let step = self.drain.min((pts_us - self.last_pts).clamp(0, 100_000) / DRAIN_DIV);
            next -= step;
            self.drain -= step;
        }
        let floor = self.base[0].min(self.base[1]);
        next = next.min(floor + MAX_DELAY.as_micros() as i64);
        self.offset = Some(next);
        self.last_pts = self.last_pts.max(pts_us);

        if now_us - self.window_start >= WINDOW_US {
            self.drain = (self.min_slack - KEEP_SLACK_US).max(0);
            self.min_slack = i64::MAX;
            self.window_start = now_us;
            self.base = [transit, self.base[0]];
        }
        pts_us + next
    }

    /// Atraso extra atual sobre o mínimo da conexão.
    pub fn delay(&self) -> Duration {
        let floor = self.base[0].min(self.base[1]);
        Duration::from_micros(self.offset.map_or(0, |o| (o - floor).max(0)) as u64)
    }

    /// Quadros que chegaram depois da hora desde a última chamada.
    pub fn take_late(&mut self) -> u32 {
        std::mem::take(&mut self.late)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: i64 = 16_667;

    #[test]
    fn steady_network_adds_almost_no_delay() {
        let mut p = Playout::default();
        for i in 0..600 {
            let pts = i * FRAME;
            let now = pts + 1_000_000 + (i % 3) * 1000;
            assert!(p.arrive(now, pts) - now < 10_000);
        }
        assert!(p.delay() < Duration::from_millis(10));
        assert_eq!(p.take_late(), 0);
    }

    #[test]
    fn burst_after_a_stall_is_spread_out() {
        let mut p = Playout::default();
        let mut due = Vec::new();
        for i in 0..120 {
            let pts = i * FRAME;
            // Quadros 30 a 44 ficam presos e chegam todos juntos.
            let now = if (30..45).contains(&i) { 45 * FRAME + 5_000 } else { pts + 5_000 };
            due.push(p.arrive(now, pts).max(now));
        }
        let gaps: Vec<i64> = due.windows(2).map(|w| w[1] - w[0]).collect();
        assert_eq!(gaps.iter().filter(|g| **g > 100_000).count(), 1, "uma parada só");
        assert!(gaps[31..].iter().all(|g| *g > 10_000 && *g < 25_000), "depois da parada volta ao ritmo: {gaps:?}");
    }

    #[test]
    fn delay_shrinks_when_the_network_recovers_and_is_capped() {
        let mut p = Playout::default();
        p.arrive(0, 0);
        p.arrive(FRAME + 900_000, FRAME);
        assert!(p.delay() > Duration::from_millis(800));
        for i in 2..6000 {
            p.arrive(i * FRAME, i * FRAME);
        }
        assert!(p.delay() < Duration::from_millis(30), "{:?}", p.delay());
        p.arrive(6000 * FRAME + 5_000_000, 6000 * FRAME);
        assert!(p.delay() <= MAX_DELAY);
    }

    #[test]
    fn clock_jump_restarts_instead_of_freezing() {
        let mut p = Playout::default();
        p.arrive(1_000_000, 0);
        let now = 1_000_000 - 3_600_000_000;
        assert_eq!(p.arrive(now, FRAME), now);
    }
}
