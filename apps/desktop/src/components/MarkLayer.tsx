// Desenhar e pingar por cima de uma transmissão da sala. Tudo some sozinho em poucos segundos.
// Quem transmite pode desligar na própria tela; cada pessoa pode esconder nos Ajustes.
import { useCallback, useEffect, useRef, useState, type RefObject } from 'react';
import { api, type MarkData, type RoomExtras } from '../api';
import { MarkScene, MARK_SCALE } from '../markScene';
import { marksShown, onRoomEvent } from '../roomEvents';
import { Pencil, Target } from '../icons';

export type MarkTool = 'pen' | 'ping' | null;
export interface Me { id: string; name: string; color: string }

/** Envia os pontos de um traço em pedaços a cada ~40 ms (cabe no limite da sala e parece contínuo). */
const FLUSH_MS = 40;
const MAX_POINTS = 64;
/** Distância mínima entre pontos (fração do vídeo): menos pacotes sem perder a forma. */
const MIN_STEP = 0.0025;

/** Estado do chat/desenhos da sala atual, recarregado quando o backend avisa que mudou. */
export function useRoomExtras(): RoomExtras | null {
  const [x, setX] = useState<RoomExtras | null>(null);
  useEffect(() => {
    let alive = true;
    const load = () => { api.roomExtras().then((v) => alive && setX(v)).catch(() => {}); };
    load();
    const un = onRoomEvent('room-extra', load);
    return () => { alive = false; un(); };
  }, []);
  return x;
}

export function useMarksShown(): boolean {
  const [on, setOn] = useState(marksShown);
  useEffect(() => {
    const h = () => setOn(marksShown());
    window.addEventListener('arca-marks-shown', h);
    return () => window.removeEventListener('arca-marks-shown', h);
  }, []);
  return on;
}

/** Quem sou eu (id, nome e cor) para os desenhos saírem com a minha cor. */
export function useMe(): Me | null {
  const [me, setMe] = useState<Me | null>(null);
  useEffect(() => {
    let alive = true;
    api.appInfo().then((i) => alive && setMe({ id: i.id, name: i.profile.nick, color: i.profile.color })).catch(() => {});
    return () => { alive = false; };
  }, []);
  return me;
}

/** Por que não dá para desenhar nesta tela (ou `null` se dá). */
export function marksBlocked(extras: RoomExtras | null, streamId: string, streamerName: string): string | null {
  if (!extras) return 'Carregando…';
  if (!extras.available) return 'Quem criou a sala usa uma versão do ArcaCast sem desenhos';
  if (extras.marksOff.includes(streamId)) return `${streamerName} desligou os desenhos nesta tela`;
  return null;
}

/** Retângulo onde o vídeo aparece dentro do bloco (o vídeo usa `object-fit: contain`). */
function videoRect(video: HTMLCanvasElement | null, cw: number, ch: number) {
  const vw = video?.width ?? 0;
  const vh = video?.height ?? 0;
  if (!vw || !vh || !cw || !ch) return { x: 0, y: 0, w: cw, h: ch };
  const s = Math.min(cw / vw, ch / vh);
  const w = vw * s;
  const h = vh * s;
  return { x: (cw - w) / 2, y: (ch - h) / 2, w, h };
}

const norm = (v: number) => Math.round(Math.min(1, Math.max(0, v)) * MARK_SCALE);

export function MarkLayer({
  streamId, videoRef, tool, onToolDone, me, enabled,
}: {
  streamId: string;
  videoRef: RefObject<HTMLCanvasElement | null>;
  tool: MarkTool;
  /** O ping é de um clique só: volta para a ferramenta nenhuma depois. */
  onToolDone: () => void;
  me: Me;
  /** Desligado (pela pessoa ou por quem transmite): não mostra nada e não aceita desenho. */
  enabled: boolean;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const scene = useRef(new MarkScene());
  const raf = useRef(0);
  const drawing = useRef<{ stroke: number; pending: [number, number][]; last: [number, number]; timer: number } | null>(null);

  const paint = useCallback(() => {
    raf.current = 0;
    const c = canvasRef.current;
    const ctx = c?.getContext('2d');
    if (!c || !ctx) return;
    const dpr = window.devicePixelRatio || 1;
    const cw = c.clientWidth;
    const ch = c.clientHeight;
    if (c.width !== Math.round(cw * dpr) || c.height !== Math.round(ch * dpr)) {
      c.width = Math.round(cw * dpr);
      c.height = Math.round(ch * dpr);
    }
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, c.width, c.height);
    const r = videoRect(videoRef.current, cw, ch);
    ctx.setTransform(dpr, 0, 0, dpr, r.x * dpr, r.y * dpr);
    scene.current.draw(ctx, r.w, r.h);
    if (!scene.current.empty) raf.current = requestAnimationFrame(paint);
  }, [videoRef]);

  const kick = useCallback(() => {
    if (!raf.current) raf.current = requestAnimationFrame(paint);
  }, [paint]);

  useEffect(() => () => cancelAnimationFrame(raf.current), []);

  useEffect(() => {
    if (!enabled) {
      scene.current.clear();
      kick();
      return;
    }
    return onRoomEvent('room-mark', (e) => {
      // O que eu desenho já aparece na hora, sem esperar a volta.
      if (e.stream !== streamId || e.from === me.id) return;
      scene.current.add(e.from, e.mark, e.color, e.name);
      kick();
    });
  }, [enabled, streamId, me.id, kick]);

  useEffect(() => {
    const c = canvasRef.current;
    if (!c) return;
    const ro = new ResizeObserver(() => kick());
    ro.observe(c);
    return () => ro.disconnect();
  }, [kick]);

  const send = (mark: MarkData) => {
    void api.sendMark(streamId, mark).catch(() => {});
  };

  /** Ponto relativo ao vídeo; fora da imagem dá `null`, ou a borda mais próxima com `clamp`. */
  const toPoint = (e: React.PointerEvent, clamp = false): [number, number] | null => {
    const c = canvasRef.current!;
    const b = c.getBoundingClientRect();
    const r = videoRect(videoRef.current, b.width, b.height);
    const x = (e.clientX - b.left - r.x) / r.w;
    const y = (e.clientY - b.top - r.y) / r.h;
    if (clamp) return [Math.min(1, Math.max(0, x)), Math.min(1, Math.max(0, y))];
    if (x < 0 || y < 0 || x > 1 || y > 1) return null;
    return [x, y];
  };

  const flush = (last: boolean) => {
    const d = drawing.current;
    if (!d || (!d.pending.length && !last)) return;
    const points = d.pending.splice(0, MAX_POINTS).map(([x, y]) => [norm(x), norm(y)] as [number, number]);
    const mark: MarkData = { kind: 'stroke', stroke: d.stroke, points, last: last && !d.pending.length };
    scene.current.add(me.id, mark, me.color, me.name);
    kick();
    send(mark);
    if (d.pending.length) flush(last);
  };

  const onDown = (e: React.PointerEvent) => {
    if (!enabled || !tool || e.button !== 0) return;
    const p = toPoint(e);
    if (!p) return;
    e.preventDefault();
    e.stopPropagation();
    if (tool === 'ping') {
      const mark: MarkData = { kind: 'ping', x: norm(p[0]), y: norm(p[1]) };
      scene.current.add(me.id, mark, me.color, me.name);
      kick();
      send(mark);
      onToolDone();
      return;
    }
    canvasRef.current!.setPointerCapture(e.pointerId);
    const stroke = (Math.random() * 0xffffffff) >>> 0;
    drawing.current = { stroke, pending: [p], last: p, timer: window.setInterval(() => flush(false), FLUSH_MS) };
  };

  const onMove = (e: React.PointerEvent) => {
    const d = drawing.current;
    if (!d) return;
    const raw = toPoint(e, true)!;
    if (Math.hypot(raw[0] - d.last[0], raw[1] - d.last[1]) < MIN_STEP) return;
    d.last = raw;
    d.pending.push(raw);
    if (d.pending.length >= MAX_POINTS) flush(false);
  };

  const onUp = () => {
    const d = drawing.current;
    if (!d) return;
    clearInterval(d.timer);
    flush(true);
    drawing.current = null;
  };

  useEffect(() => () => { if (drawing.current) clearInterval(drawing.current.timer); }, []);

  const active = enabled && !!tool;
  return (
    <canvas
      ref={canvasRef}
      className={`mark-layer ${active ? `tool-${tool}` : ''}`}
      onPointerDown={onDown}
      onPointerMove={onMove}
      onPointerUp={onUp}
      onPointerCancel={onUp}
      onDoubleClick={active ? (e) => e.stopPropagation() : undefined}
    />
  );
}

/** Botões Desenhar / Pingar para a barra de controles do bloco. */
export function MarkTools({ tool, setTool, blocked }: { tool: MarkTool; setTool: (t: MarkTool) => void; blocked: string | null }) {
  // Esc larga a ferramenta.
  useEffect(() => {
    if (!tool) return;
    const h = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); setTool(null); } };
    window.addEventListener('keydown', h, true);
    return () => window.removeEventListener('keydown', h, true);
  }, [tool, setTool]);
  useEffect(() => { if (blocked) setTool(null); }, [blocked, setTool]);

  return (
    <>
      <button
        className={`icon-btn sm mark-tool ${tool === 'pen' ? 'on' : ''}`}
        disabled={!!blocked}
        title={blocked ?? (tool === 'pen' ? 'Parar de desenhar (Esc)' : 'Desenhar na tela (some em poucos segundos)')}
        onClick={() => setTool(tool === 'pen' ? null : 'pen')}
      >
        <Pencil />
      </button>
      <button
        className={`icon-btn sm mark-tool ${tool === 'ping' ? 'on' : ''}`}
        disabled={!!blocked}
        title={blocked ?? (tool === 'ping' ? 'Cancelar (Esc)' : 'Pingar: clique num ponto da tela para todos verem')}
        onClick={() => setTool(tool === 'ping' ? null : 'ping')}
      >
        <Target />
      </button>
    </>
  );
}
