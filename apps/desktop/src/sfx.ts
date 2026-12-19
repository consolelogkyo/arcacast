// Sintetizador de efeitos sonoros (Web Audio API, zero latência e zero arquivos externos).
// Volume inicial pré-configurado em 50% (0.50). Só eventos do app tocam som (sala, transmissão,
// pedidos, erros); cliques em botões são silenciosos (decisão do dono do projeto na v0.5).

const KEY_ENABLED = 'arca.sfx.enabled';
const KEY_VOL = 'arca.sfx.vol_v2';

let ctx: AudioContext | null = null;

let enabled = (() => {
  try { return localStorage.getItem(KEY_ENABLED) !== '0'; } catch { return true; }
})();

let masterVol = (() => {
  try {
    const raw = localStorage.getItem(KEY_VOL);
    if (raw === null) return 0.5; // Padrão de fábrica: 50%
    const v = Number(raw);
    return Number.isFinite(v) && v >= 0 && v <= 1.5 ? v : 0.5;
  } catch {
    return 0.5;
  }
})();

function getCtx(): AudioContext | null {
  if (!enabled || masterVol <= 0.001) return null;
  if (typeof AudioContext === 'undefined') return null;
  if (!ctx) {
    try { ctx = new AudioContext(); } catch { return null; }
  }
  if (ctx.state === 'suspended') {
    void ctx.resume().catch(() => {});
  }
  return ctx;
}

interface ToneSpec {
  freq: number;
  endFreq?: number;
  delay?: number;
  dur: number;
  gain: number;
  type?: OscillatorType;
  filterHz?: number;
}

function playNotes(notes: ToneSpec[]) {
  const c = getCtx();
  if (!c) return;
  const t0 = c.currentTime;
  for (const n of notes) {
    const start = t0 + (n.delay ?? 0);
    const stop = start + n.dur + 0.02;
    const osc = c.createOscillator();
    const gain = c.createGain();
    osc.type = n.type ?? 'sine';
    osc.frequency.setValueAtTime(n.freq, start);
    if (n.endFreq && n.endFreq !== n.freq) {
      osc.frequency.exponentialRampToValueAtTime(Math.max(20, n.endFreq), start + n.dur);
    }

    const peak = Math.min(1, n.gain * masterVol);
    gain.gain.setValueAtTime(0.0001, start);
    gain.gain.linearRampToValueAtTime(peak, start + Math.min(0.012, n.dur * 0.25));
    gain.gain.exponentialRampToValueAtTime(0.0001, start + n.dur);

    if (n.filterHz) {
      const flt = c.createBiquadFilter();
      flt.type = 'lowpass';
      flt.frequency.setValueAtTime(n.filterHz, start);
      osc.connect(flt);
      flt.connect(gain);
    } else {
      osc.connect(gain);
    }
    gain.connect(c.destination);
    osc.start(start);
    osc.stop(stop);
  }
}

/** Saída de áudio já com o volume dos Ajustes (null se o som estiver desligado). Usada pelo tema de Natal. */
export function audioOut(): { c: AudioContext; vol: number } | null {
  const c = getCtx();
  return c ? { c, vol: masterVol } : null;
}

export const sfx = {
  isEnabled: () => enabled,
  setEnabled: (v: boolean) => {
    enabled = v;
    try { localStorage.setItem(KEY_ENABLED, v ? '1' : '0'); } catch { /* ignore */ }
  },
  getVolume: () => masterVol,
  setVolume: (v: number) => {
    masterVol = Math.max(0, Math.min(1.5, v));
    try { localStorage.setItem(KEY_VOL, String(masterVol)); } catch { /* ignore */ }
  },

  /** Você criou ou entrou numa Sala em grupo. */
  roomJoin: () => {
    playNotes([
      { freq: 587.33, dur: 0.11, gain: 0.14, type: 'sine' },
      { freq: 880.0, delay: 0.075, dur: 0.18, gain: 0.15, type: 'triangle', filterHz: 2600 },
    ]);
  },

  /** Você saiu ou fechou a Sala. */
  roomLeave: () => {
    playNotes([
      { freq: 523.25, dur: 0.09, gain: 0.13, type: 'sine' },
      { freq: 349.23, delay: 0.07, dur: 0.16, gain: 0.13, type: 'triangle', filterHz: 1600 },
    ]);
  },

  /** Outro usuário entrou na Sala. */
  peerJoin: () => {
    playNotes([
      { freq: 659.25, dur: 0.08, gain: 0.12, type: 'sine' },
      { freq: 987.77, delay: 0.065, dur: 0.13, gain: 0.13, type: 'sine' },
    ]);
  },

  /** Outro usuário saiu da Sala. */
  peerLeave: () => {
    playNotes([
      { freq: 493.88, dur: 0.075, gain: 0.11, type: 'sine' },
      { freq: 369.99, delay: 0.06, dur: 0.12, gain: 0.11, type: 'sine' },
    ]);
  },

  /** Transmissão de tela iniciada ("Go Live"). */
  streamStart: () => {
    playNotes([
      { freq: 523.25, dur: 0.08, gain: 0.13, type: 'triangle', filterHz: 2800 },
      { freq: 783.99, delay: 0.065, dur: 0.09, gain: 0.13, type: 'triangle', filterHz: 3000 },
      { freq: 1046.5, delay: 0.13, dur: 0.22, gain: 0.15, type: 'sine' },
    ]);
  },

  /** Transmissão de tela encerrada. */
  streamStop: () => {
    playNotes([
      { freq: 783.99, dur: 0.08, gain: 0.12, type: 'sine' },
      { freq: 523.25, delay: 0.07, dur: 0.16, gain: 0.12, type: 'triangle', filterHz: 1900 },
    ]);
  },

  /** Pedido para entrar na sala ou solicitação de contato. */
  request: () => {
    playNotes([
      { freq: 698.46, dur: 0.09, gain: 0.15, type: 'sine' },
      { freq: 1046.5, delay: 0.09, dur: 0.16, gain: 0.16, type: 'sine' },
      { freq: 1396.9, delay: 0.18, dur: 0.20, gain: 0.12, type: 'sine' },
    ]);
  },

  /** Mensagem de um contato. */
  message: () => {
    playNotes([
      { freq: 880, dur: 0.07, gain: 0.11, type: 'sine' },
      { freq: 1174.7, delay: 0.06, dur: 0.12, gain: 0.11, type: 'sine' },
    ]);
  },

  /** Alguém pingou uma tela da sala (curto e baixo). */
  ping: () => {
    playNotes([
      { freq: 1318.5, dur: 0.06, gain: 0.08, type: 'sine' },
      { freq: 1760, delay: 0.05, dur: 0.1, gain: 0.07, type: 'sine' },
    ]);
  },

  /** Erro ou ação bloqueada. */
  error: () => {
    playNotes([
      { freq: 240, endFreq: 170, dur: 0.11, gain: 0.15, type: 'sawtooth', filterHz: 750 },
      { freq: 190, endFreq: 140, delay: 0.09, dur: 0.14, gain: 0.14, type: 'sawtooth', filterHz: 650 },
    ]);
  },
};
