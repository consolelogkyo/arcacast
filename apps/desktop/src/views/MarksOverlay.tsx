// Janela transparente sobre a tela/janela transmitida (janela "marks"): mostra a quem transmite os
// desenhos e pings da sala. Não recebe cliques e fica fora da captura, então não entra no vídeo.
import { useEffect, useRef } from 'react';
import { api, type MarkEvent } from '../api';
import { MarkScene } from '../markScene';
import { onRoomEvent } from '../roomEvents';

export function MarksOverlay() {
  const canvasRef = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    document.documentElement.classList.add('overlay');
    document.title = 'ArcaCast desenhos';
    const scene = new MarkScene();
    let raf = 0;
    let me = '';
    const paint = () => {
      raf = 0;
      const c = canvasRef.current;
      const ctx = c?.getContext('2d');
      if (!c || !ctx) return;
      const dpr = window.devicePixelRatio || 1;
      const w = window.innerWidth;
      const h = window.innerHeight;
      if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
        c.width = Math.round(w * dpr);
        c.height = Math.round(h * dpr);
      }
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.clearRect(0, 0, c.width, c.height);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      scene.draw(ctx, w, h);
      if (!scene.empty) raf = requestAnimationFrame(paint);
    };
    const kick = () => { if (!raf) raf = requestAnimationFrame(paint); };
    const add = (e: MarkEvent) => {
      if (me && e.stream !== me) return;
      scene.add(e.from, e.mark, e.color, e.name);
      kick();
    };
    const un1 = onRoomEvent('room-mark', add);
    const un2 = onRoomEvent('marks-clear', () => { scene.clear(); kick(); });
    window.addEventListener('resize', kick);
    void api.appInfo().then((i) => {
      me = i.id;
      return api.recentMarks();
    }).then((list) => list.forEach(add)).catch(() => {});
    return () => {
      un1();
      un2();
      window.removeEventListener('resize', kick);
      cancelAnimationFrame(raf);
    };
  }, []);

  return <canvas ref={canvasRef} className="marks-overlay" />;
}
