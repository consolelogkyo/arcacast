// TEMA DE NATAL (temporário, só na 1.3.0; ver seasonal.ts). Sons natalinos sintetizados na hora:
// sininhos de trenó (ruído filtrado em rajadas) e sinos (parciais senoidais com decaimento).
// Com o tema ligado, os sons de evento do app trocam por estes; o volume e o "sem som" dos Ajustes
// continuam valendo (usa a mesma saída do sfx.ts). Para tirar: apague este arquivo e a linha em main.tsx.
import { audioOut, sfx } from './sfx';
import { christmasOn } from './seasonal';

let noise: AudioBuffer | null = null;

function noiseBuffer(c: AudioContext) {
  if (noise && noise.sampleRate === c.sampleRate) return noise;
  const b = c.createBuffer(1, Math.round(c.sampleRate * 0.25), c.sampleRate);
  const d = b.getChannelData(0);
  for (let i = 0; i < d.length; i++) d[i] = Math.random() * 2 - 1;
  noise = b;
  return b;
}

/** Sino: fundamental + parciais de sino (levemente inarmônicos), ataque rápido e cauda longa. */
function bell(c: AudioContext, out: AudioNode, freq: number, at: number, gain: number, len = 0.9) {
  const partials: [number, number, number][] = [[1, 1, 1], [2.01, 0.45, 0.6], [3.02, 0.22, 0.4], [4.17, 0.12, 0.25]];
  for (const [mul, amp, decay] of partials) {
    const o = c.createOscillator();
    const g = c.createGain();
    o.type = 'sine';
    o.frequency.setValueAtTime(freq * mul, at);
    const end = at + len * decay;
    g.gain.setValueAtTime(0.0001, at);
    g.gain.linearRampToValueAtTime(gain * amp, at + 0.004);
    g.gain.exponentialRampToValueAtTime(0.0001, end);
    o.connect(g).connect(out);
    o.start(at);
    o.stop(end + 0.02);
  }
}

/** Sininhos de trenó: várias rajadas curtas e agudas, como uma sacudida. */
function jingle(c: AudioContext, out: AudioNode, at: number, gain: number, shakes = 7, spread = 0.32) {
  const buf = noiseBuffer(c);
  for (let i = 0; i < shakes; i++) {
    const t = at + (spread * i) / shakes + Math.random() * 0.018;
    const src = c.createBufferSource();
    src.buffer = buf;
    const bp = c.createBiquadFilter();
    bp.type = 'bandpass';
    bp.frequency.setValueAtTime(6200 + Math.random() * 3200, t);
    bp.Q.setValueAtTime(9, t);
    const g = c.createGain();
    const peak = gain * (i % 2 ? 0.7 : 1) * (1 - i / (shakes * 1.6));
    g.gain.setValueAtTime(0.0001, t);
    g.gain.linearRampToValueAtTime(peak, t + 0.003);
    g.gain.exponentialRampToValueAtTime(0.0001, t + 0.09);
    src.connect(bp).connect(g).connect(out);
    src.start(t, Math.random() * 0.1, 0.11);
  }
}

type Score = (c: AudioContext, out: AudioNode, t: number) => void;

function play(score: Score) {
  const o = audioOut();
  if (!o) return;
  const out = o.c.createGain();
  out.gain.value = Math.min(1.2, o.vol);
  out.connect(o.c.destination);
  score(o.c, out, o.c.currentTime + 0.01);
}

// Notas (Hz)
const C5 = 523.25, D5 = 587.33, E5 = 659.25, G5 = 783.99, A5 = 880, B5 = 987.77;
const C6 = 1046.5, D6 = 1174.66, E6 = 1318.51, G6 = 1567.98, A6 = 1760, C7 = 2093;

export const xmasSfx = {
  /** O enfeite pousando na abertura: um "plim" de vidro com sininhos. */
  splash: () => play((c, o, t) => { jingle(c, o, t, 0.05, 6, 0.4); bell(c, o, C7, t + 0.05, 0.05, 1.1); bell(c, o, G6, t + 0.2, 0.04, 1.2); }),
  /** Biscoito clicado: o comecinho de "Jingle Bells" (melodia de 1857, domínio público). */
  jingleBells: () => play((c, o, t) => {
    const q = 0.21;
    const notes: [number, number][] = [[E5, 1], [E5, 1], [E5, 2], [E5, 1], [E5, 1], [E5, 2], [E5, 1], [G5, 1], [C5, 1.5], [D5, 0.5], [E5, 4]];
    let at = t;
    for (const [f, beats] of notes) {
      bell(c, o, f, at, 0.11, Math.min(1.3, 0.45 + beats * 0.22));
      at += beats * q;
    }
    for (let k = 0; k < 4; k++) jingle(c, o, t + k * q * 4, 0.035, 5, 0.2);
  }),
  roomJoin: () => play((c, o, t) => { jingle(c, o, t, 0.06); bell(c, o, G5, t + 0.03, 0.1); bell(c, o, D6, t + 0.15, 0.1, 1.1); }),
  roomLeave: () => play((c, o, t) => { bell(c, o, D6, t, 0.08); bell(c, o, G5, t + 0.14, 0.08, 1); }),
  peerJoin: () => play((c, o, t) => { jingle(c, o, t, 0.045, 5, 0.22); bell(c, o, E6, t + 0.02, 0.08); }),
  peerLeave: () => play((c, o, t) => { bell(c, o, B5, t, 0.07, 0.7); }),
  streamStart: () => play((c, o, t) => {
    jingle(c, o, t, 0.06, 8, 0.45);
    bell(c, o, E6, t + 0.02, 0.1, 0.5); bell(c, o, E6, t + 0.2, 0.1, 0.5); bell(c, o, E6, t + 0.38, 0.11, 1.2);
  }),
  streamStop: () => play((c, o, t) => { bell(c, o, G5, t, 0.08); bell(c, o, C5, t + 0.15, 0.08, 1.1); }),
  request: () => play((c, o, t) => { jingle(c, o, t, 0.05, 6, 0.3); bell(c, o, C6, t, 0.08); bell(c, o, E6, t + 0.1, 0.08); bell(c, o, G6, t + 0.2, 0.09, 1.1); }),
  message: () => play((c, o, t) => { bell(c, o, A6, t, 0.06, 0.6); jingle(c, o, t, 0.025, 3, 0.12); }),
  ping: () => play((c, o, t) => { bell(c, o, A5, t, 0.08, 0.5); bell(c, o, E6, t + 0.07, 0.07, 0.7); }),
};

/** Troca os sons de evento pelos natalinos enquanto o tema estiver ligado (o de erro continua o normal). */
export function installChristmasSounds() {
  const keys = ['roomJoin', 'roomLeave', 'peerJoin', 'peerLeave', 'streamStart', 'streamStop', 'request', 'message', 'ping'] as const;
  for (const k of keys) {
    const base = sfx[k];
    sfx[k] = () => (christmasOn() ? xmasSfx[k]() : base());
  }
}
