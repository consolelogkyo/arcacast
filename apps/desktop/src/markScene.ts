// Desenhos e pings temporários: guardados aqui por alguns segundos e desenhados num <canvas>.
// Coordenadas chegam de 0 a 65535 (relativas ao quadro de vídeo) e viram pixels na hora de desenhar.
import type { MarkData } from './api';

export const MARK_SCALE = 65535;
/** Quanto tempo um traço fica inteiro depois do último ponto, e quanto leva para sumir. */
const STROKE_HOLD_MS = 2600;
const STROKE_FADE_MS = 900;
const PING_MS = 2800;
const DEFAULT_COLOR = '#FF5500';

interface Stroke { color: string; pts: [number, number][]; updated: number }
interface Ping { x: number; y: number; color: string; name: string; at: number }

/** Cor de perfil segura para o canvas (vem de outra pessoa: só aceita #RGB/#RRGGBB). */
export function safeColor(c: string | undefined): string {
  const hex = (c ?? '').split(':')[0].trim();
  return /^#[0-9a-fA-F]{3}([0-9a-fA-F]{3})?$/.test(hex) ? hex : DEFAULT_COLOR;
}

export class MarkScene {
  private strokes = new Map<string, Stroke>();
  private pings: Ping[] = [];

  /** Acrescenta um desenho ou ping de `from`. Devolve `true` se for um ping (para tocar o som). */
  add(from: string, mark: MarkData, color: string, name: string, now = performance.now()): boolean {
    if (mark.kind === 'clear') {
      for (const k of [...this.strokes.keys()]) if (k.startsWith(`${from}:`)) this.strokes.delete(k);
      return false;
    }
    if (mark.kind === 'ping') {
      this.pings.push({ x: mark.x / MARK_SCALE, y: mark.y / MARK_SCALE, color: safeColor(color), name, at: now });
      if (this.pings.length > 24) this.pings.shift();
      return true;
    }
    const key = `${from}:${mark.stroke}`;
    let s = this.strokes.get(key);
    if (!s) {
      if (this.strokes.size > 200) return false;
      s = { color: safeColor(color), pts: [], updated: now };
      this.strokes.set(key, s);
    }
    for (const [x, y] of mark.points) {
      if (s.pts.length < 4000) s.pts.push([x / MARK_SCALE, y / MARK_SCALE]);
    }
    s.updated = now;
    return false;
  }

  clear() {
    this.strokes.clear();
    this.pings = [];
  }

  get empty() {
    return this.strokes.size === 0 && this.pings.length === 0;
  }

  /** Desenha tudo em `w`×`h` pixels (a partir da origem atual do contexto) e remove o que já sumiu. */
  draw(ctx: CanvasRenderingContext2D, w: number, h: number, now = performance.now()) {
    const lw = Math.max(3, Math.min(w, h) * 0.006);
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    for (const [k, s] of this.strokes) {
      const age = now - s.updated;
      if (age > STROKE_HOLD_MS + STROKE_FADE_MS) {
        this.strokes.delete(k);
        continue;
      }
      ctx.globalAlpha = age < STROKE_HOLD_MS ? 1 : 1 - (age - STROKE_HOLD_MS) / STROKE_FADE_MS;
      // Contorno escuro por baixo: o traço aparece em qualquer fundo.
      for (const [color, width] of [['rgba(0,0,0,.55)', lw + 3], [s.color, lw]] as const) {
        ctx.strokeStyle = color;
        ctx.lineWidth = width;
        ctx.beginPath();
        s.pts.forEach(([x, y], i) => (i === 0 ? ctx.moveTo(x * w, y * h) : ctx.lineTo(x * w, y * h)));
        if (s.pts.length === 1) ctx.lineTo(s.pts[0][0] * w + 0.1, s.pts[0][1] * h);
        ctx.stroke();
      }
    }
    this.pings = this.pings.filter((p) => now - p.at < PING_MS);
    const r0 = Math.max(10, Math.min(w, h) * 0.018);
    for (const p of this.pings) {
      const t = (now - p.at) / PING_MS;
      const x = p.x * w;
      const y = p.y * h;
      ctx.globalAlpha = t < 0.75 ? 1 : 1 - (t - 0.75) / 0.25;
      // Ondas saindo do ponto.
      for (let i = 0; i < 2; i++) {
        const k = ((now - p.at) / 900 + i * 0.5) % 1;
        ctx.strokeStyle = p.color;
        ctx.lineWidth = Math.max(2, r0 * 0.22) * (1 - k);
        ctx.beginPath();
        ctx.arc(x, y, r0 + r0 * 2.2 * k, 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.fillStyle = 'rgba(0,0,0,.55)';
      ctx.beginPath();
      ctx.arc(x, y, r0 * 0.62, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = p.color;
      ctx.beginPath();
      ctx.arc(x, y, r0 * 0.45, 0, Math.PI * 2);
      ctx.fill();
      if (p.name) {
        const fs = Math.max(11, Math.round(r0 * 0.85));
        ctx.font = `600 ${fs}px Inter, "Segoe UI", sans-serif`;
        const tw = ctx.measureText(p.name).width;
        const bx = Math.min(Math.max(x - tw / 2 - 7, 2), w - tw - 16);
        const by = y + r0 * 1.15;
        ctx.fillStyle = 'rgba(10,11,13,.82)';
        ctx.beginPath();
        ctx.roundRect(bx, by, tw + 14, fs + 8, 6);
        ctx.fill();
        ctx.fillStyle = '#fff';
        ctx.fillText(p.name, bx + 7, by + fs + 1);
      }
    }
    ctx.globalAlpha = 1;
  }
}
