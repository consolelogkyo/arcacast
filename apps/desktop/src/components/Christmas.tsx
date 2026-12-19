// TEMA DE NATAL (temporário, só na 1.3.0; ver seasonal.ts). Abertura natalina, neve e enfeites.
// Os enfeites fixos (gorros, luzinhas, azevinho) são só CSS em xmas.css, ligados pela classe `html.xmas`.
import { useEffect, useRef, useState } from 'react';
import { christmasOn } from '../seasonal';
import { xmasSfx } from '../xmasSfx';

/** O tema está ligado agora (acompanha o botão dos Ajustes). */
export function useChristmas(): boolean {
  const [on, setOn] = useState(christmasOn);
  useEffect(() => {
    const h = () => setOn(christmasOn());
    window.addEventListener('arca-xmas', h);
    return () => window.removeEventListener('arca-xmas', h);
  }, []);
  return on;
}

/** Números "aleatórios" fixos: a neve sai igual a cada render, sem pular. */
function seeded(n: number, seed: number) {
  let s = seed;
  return Array.from({ length: n }, () => {
    s = (s * 9301 + 49297) % 233280;
    return s / 233280;
  });
}

function flakes(count: number, seed: number, minDur: number, maxDur: number) {
  const r = seeded(count * 5, seed);
  return Array.from({ length: count }, (_, i) => ({
    left: `${(r[i * 5] * 100).toFixed(2)}%`,
    size: 2 + Math.round(r[i * 5 + 1] * 3),
    dur: minDur + r[i * 5 + 2] * (maxDur - minDur),
    // Atraso negativo: a neve já está caindo quando aparece, não começa toda do alto.
    delay: -r[i * 5 + 3] * maxDur,
    drift: Math.round((r[i * 5 + 4] - 0.5) * 60),
    alpha: 0.35 + r[i * 5 + 1] * 0.5,
  }));
}

const APP_FLAKES = flakes(26, 7, 14, 26);
const SPLASH_FLAKES = flakes(48, 3, 4, 8);

/** Neve leve atrás do conteúdo (só transform/opacity, na GPU). */
export function Snow({ splash = false }: { splash?: boolean }) {
  const list = splash ? SPLASH_FLAKES : APP_FLAKES;
  return (
    <div className={splash ? 'xm-snow splash' : 'xm-snow'} aria-hidden="true">
      {list.map((f, i) => (
        <i key={i} className="xm-flake" style={{
          left: f.left, width: f.size, height: f.size, opacity: f.alpha,
          animationDuration: `${f.dur}s`, animationDelay: `${f.delay}s`,
          ['--drift' as string]: `${f.drift}px`,
        }} />
      ))}
    </div>
  );
}

/** Gorro de Papai Noel (64×64). */
export function SantaHat(p: React.SVGProps<SVGGElement>) {
  return (
    <g {...p}>
      <path d="M10 44 C12 30 22 16 38 12 C48 10 56 14 58 22 C52 20 48 22 46 28 C44 33 44 39 45 44 Z" fill="#E5383B" />
      <path d="M38 12 C48 10 56 14 58 22 C52 20 48 22 46 28 C44 22 42 16 38 12 Z" fill="#B3262A" />
      <rect x="6" y="40" width="44" height="12" rx="6" fill="#F4F4F5" />
      <circle cx="58" cy="23" r="6" fill="#F4F4F5" />
    </g>
  );
}

// Varal de luzinhas embaixo do emblema (curva quadrática; as lâmpadas ficam em pontos dela).
const GARLAND = { x0: -190, y0: -40, cx: 0, cy: 190, x1: 190, y1: -40 };
const BULB_COLORS = ['#FF4D4F', '#F7C948', '#3DDC84', '#FF5500', '#7CC4FF'];
const BULBS = Array.from({ length: 11 }, (_, i) => {
  const t = (i + 0.5) / 11;
  const u = 1 - t;
  return {
    x: Math.round(u * u * GARLAND.x0 + 2 * u * t * GARLAND.cx + t * t * GARLAND.x1),
    y: Math.round(u * u * GARLAND.y0 + 2 * u * t * GARLAND.cy + t * t * GARLAND.y1) + 7,
    color: BULB_COLORS[i % BULB_COLORS.length],
    i,
  };
});
const SPARKLES = [[-120, -58], [128, -40], [-150, 22], [150, 34], [-60, -88], [74, -84]];
const WORD = 'ARCACAST';
const SEGMENTS = 14;

/**
 * Abertura natalina, no lugar da BootSplash e com os mesmos tempos (BOOT_REVEAL_MS / BOOT_TOTAL_MS):
 * neve, o "A" desenhado ganha um gorro, o ponto laranja desce num fio como uma bola de Natal e balança,
 * o varal de luzinhas acende e a íris abre revelando o Hub.
 */
export function ChristmasSplash() {
  const g = GARLAND;
  // "Plim" quando a bola de Natal pousa (o volume e o "sem som" dos Ajustes valem).
  useEffect(() => {
    const t = window.setTimeout(() => xmasSfx.splash(), 1650);
    return () => clearTimeout(t);
  }, []);
  return (
    <div className="boot-splash xmas-splash" aria-hidden="true">
      <div className="xm-night" />
      <Snow splash />
      <div className="xm-splash-sleigh"><Sleigh /></div>

      <div className="boot-stage">
        <svg className="boot-mesh" viewBox="-200 -100 400 200" width="400" height="200">
          <path className="xm-wire" d={`M${g.x0} ${g.y0} Q${g.cx} ${g.cy} ${g.x1} ${g.y1}`} pathLength={1} />
          {BULBS.map((b) => (
            <g key={b.i} transform={`translate(${b.x} ${b.y})`}>
              <rect className="xm-bulb-cap" x={-2} y={-9} width={4} height={4} rx={1} style={{ animationDelay: `${1250 + b.i * 60}ms` }} />
              <ellipse className="xm-bulb" rx={4.2} ry={5.6}
                style={{ fill: b.color, color: b.color, animationDelay: `${1250 + b.i * 60}ms, ${1700 + b.i * 60 + (b.i % 3) * 200}ms` }} />
            </g>
          ))}
          {SPARKLES.map(([x, y], i) => (
            <path key={i} className="xm-sparkle" transform={`translate(${x} ${y})`}
              d="M0 -7 L1.6 -1.6 L7 0 L1.6 1.6 L0 7 L-1.6 1.6 L-7 0 L-1.6 -1.6 Z"
              style={{ animationDelay: `${1500 + i * 130}ms` }} />
          ))}
        </svg>

        <svg className="boot-logo" viewBox="0 0 512 512" width="92" height="92">
          <path className="logo-a" d="M256 104 L400 392 H340 L256 214 L172 392 H112 Z" pathLength={1} />
          <rect className="logo-bar" x="176" y="322" width="160" height="34" rx="6" />
          <g className="xm-ornament">
            <line className="xm-string" x1="398" y1="-220" x2="398" y2="84" />
            <rect x="384" y="76" width="28" height="16" rx="4" fill="#F7C948" />
            <circle cx="398" cy="128" r="40" fill="#FF5500" />
            <path d="M372 112 A30 30 0 0 1 392 94" stroke="rgba(255,255,255,.55)" strokeWidth="8" strokeLinecap="round" fill="none" />
          </g>
          <g transform="translate(172 30) scale(3)"><SantaHat className="xm-hat" /></g>
        </svg>
      </div>

      <div className="boot-wordmark">
        {WORD.split('').map((ch, i) => (
          <span key={i} style={{ animationDelay: `${1250 + i * 55}ms` }}>{ch}</span>
        ))}
      </div>
      <div className="boot-sub">Boas festas · Tela e áudio em grupo</div>

      <div className="boot-status">
        <div className="boot-segments">
          {Array.from({ length: SEGMENTS }, (_, i) => (
            <i key={i} style={{ animationDelay: `${380 + i * 140}ms` }} />
          ))}
        </div>
        <div className="boot-ticker">
          <span className="t1">ACENDENDO AS LUZES</span>
          <span className="t2">EMBRULHANDO OS PACOTES</span>
          <span className="t3">FELIZ NATAL!</span>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Varal de luzinhas da barra de título: desenhado sob medida para a largura (preso nas duas pontas,
// nunca cortado no meio de uma volta) e com cada lâmpada piscando, em três grupos alternados.

const LIGHT_COLORS = ['#FF4D4F', '#FFC94D', '#3DDC84', '#6CB8FF', '#FF7A1A'];
const LIGHT_SPAN = 30;
const LIGHT_PAD = 8;

export function TitleLights() {
  const ref = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(0);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(([e]) => setW(Math.round(e.contentRect.width)));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const inner = w - LIGHT_PAD * 2;
  const n = Math.max(0, Math.round(inner / LIGHT_SPAN));
  const span = n ? inner / n : 0;
  let d = `M${LIGHT_PAD} 3`;
  for (let i = 0; i < n; i++) d += ` Q${LIGHT_PAD + span * (i + 0.5)} 13 ${LIGHT_PAD + span * (i + 1)} 3`;
  return (
    <div ref={ref} className="xm-lights" aria-hidden="true">
      {n > 0 && (
        <svg width={w} height={24} viewBox={`0 0 ${w} 24`}>
          <defs>
            {LIGHT_COLORS.map((c, i) => (
              <radialGradient key={i} id={`xm-glow-${i}`}>
                <stop offset="0" stopColor={c} stopOpacity=".75" />
                <stop offset="1" stopColor={c} stopOpacity="0" />
              </radialGradient>
            ))}
          </defs>
          <path d={d} className="xm-lights-wire" />
          {/* Pregos nas pontas: o varal fica pendurado, não cortado. */}
          <circle cx={LIGHT_PAD} cy={3} r={2.2} className="xm-lights-nail" />
          <circle cx={w - LIGHT_PAD} cy={3} r={2.2} className="xm-lights-nail" />
          {Array.from({ length: n }, (_, i) => {
            const x = LIGHT_PAD + span * (i + 0.5);
            const c = i % LIGHT_COLORS.length;
            return (
              <g key={i} transform={`translate(${x.toFixed(1)} 8)`}>
                <rect x={-1.6} y={0} width={3.2} height={3.4} rx={0.8} className="xm-lights-cap" />
                <ellipse cy={7.6} rx={3.1} ry={4.1} fill={LIGHT_COLORS[c]} opacity={0.35} />
                <g className={`xm-lit p${i % 3}`}>
                  <circle cy={7.6} r={10} fill={`url(#xm-glow-${c})`} />
                  <ellipse cy={7.6} rx={3.1} ry={4.1} fill={LIGHT_COLORS[c]} />
                  <ellipse cx={-1} cy={6} rx={0.9} ry={1.4} fill="#fff" opacity={0.6} />
                </g>
              </g>
            );
          })}
        </svg>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Trenó do Papai Noel com renas, voando da direita para a esquerda.

export function Sleigh({ className }: { className?: string }) {
  const deer = (x: number, nose: string) => (
    <g transform={`translate(${x} 0)`}>
      {/* chifres */}
      <path d="M8 10 L5 3 M5 3 L2 4 M5 3 L5 0 M11 10 L13 3 M13 3 L16 3 M13 3 L12 0" stroke="#7A4A2A" strokeWidth="1.6" strokeLinecap="round" fill="none" />
      {/* cabeça e pescoço */}
      <path d="M6 12 C6 9 12 9 12 12 L13 20 L19 22 L9 24 Z" fill="#A0673F" />
      <circle cx="4.5" cy="14" r="2.4" fill={nose} />
      <circle cx="8.5" cy="12.5" r="0.9" fill="#2A1A10" />
      {/* corpo */}
      <ellipse cx="26" cy="25" rx="13" ry="6.5" fill="#A0673F" />
      <ellipse cx="25" cy="27" rx="8" ry="3" fill="#C99A72" />
      {/* pernas galopando */}
      <path d="M16 29 L11 36 M20 30 L18 38 M32 30 L37 36 M36 28 L42 33" stroke="#7A4A2A" strokeWidth="2.6" strokeLinecap="round" />
      <path d="M38 22 L42 19" stroke="#A0673F" strokeWidth="3" strokeLinecap="round" />
    </g>
  );
  return (
    <svg className={className} viewBox="0 0 230 70" width="230" height="70" aria-hidden="true">
      {/* rastro de brilho */}
      {[0, 1, 2, 3, 4].map((i) => (
        <circle key={i} className="xm-trail" cx={206 + i * 6} cy={50 + (i % 2) * 3} r={1.6 - i * 0.2} style={{ animationDelay: `${i * 120}ms` }} />
      ))}
      {/* rédeas */}
      <path d="M22 24 Q60 30 98 26 Q125 22 150 38" stroke="#E8C26A" strokeWidth="1.2" fill="none" />
      {deer(10, '#FF3B3B')}
      {deer(60, '#5A3420')}
      {/* trenó */}
      <path d="M140 36 L196 36 C202 36 204 30 204 24 L208 22 L208 40 C208 48 200 52 190 52 L146 52 C140 52 136 46 140 36 Z" fill="#D7263D" />
      <path d="M210 58 L146 58 C136 58 132 52 134 46" stroke="#E8C26A" strokeWidth="3" fill="none" strokeLinecap="round" />
      <path d="M150 52 L148 58 M190 52 L192 58" stroke="#E8C26A" strokeWidth="2.4" />
      {/* saco de presentes */}
      <path d="M180 36 C176 24 184 14 194 16 C204 18 204 30 200 36 Z" fill="#8A5A34" />
      <rect x="186" y="20" width="9" height="9" rx="1.5" fill="#3DDC84" />
      <rect x="181" y="26" width="8" height="8" rx="1.5" fill="#6CB8FF" />
      {/* Papai Noel */}
      <ellipse cx="164" cy="32" rx="10" ry="9" fill="#E5383B" />
      <circle cx="160" cy="20" r="6.5" fill="#F2C7A5" />
      <path d="M154 22 C154 30 166 30 166 22 C163 25 157 25 154 22 Z" fill="#F4F4F5" />
      <path d="M153 18 C154 9 164 8 168 14 L171 16 L166 17 Z" fill="#E5383B" />
      <rect x="152" y="16" width="14" height="4" rx="2" fill="#F4F4F5" />
      <circle cx="171" cy="16.5" r="2.4" fill="#F4F4F5" />
      <path d="M156 30 L148 26" stroke="#E5383B" strokeWidth="4" strokeLinecap="round" />
    </svg>
  );
}

/** Passagem do trenó de tempos em tempos (só existe na tela enquanto voa). */
export function SleighFlyby({ firstAfterMs = 8000 }: { firstAfterMs?: number }) {
  const [flight, setFlight] = useState(0);
  useEffect(() => {
    let t = 0;
    const schedule = (ms: number) => {
      t = window.setTimeout(() => {
        // Não voa com a janela escondida (ninguém vê e não gasta nada).
        if (!document.hidden) setFlight((f) => f + 1);
        schedule(90_000 + Math.random() * 60_000);
      }, ms);
    };
    schedule(firstAfterMs);
    return () => clearTimeout(t);
  }, [firstAfterMs]);
  useEffect(() => {
    if (!flight) return;
    const t = window.setTimeout(() => setFlight((f) => -Math.abs(f)), 10_000);
    return () => clearTimeout(t);
  }, [flight]);
  if (flight <= 0) return null;
  return (
    <div key={flight} className="xm-flyby" aria-hidden="true">
      <div className="xm-bob"><Sleigh /></div>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Biscoito de gengibre do rodapé do Hub: acena de vez em quando; clicado, leva uma mordida e toca
// o comecinho de "Jingle Bells". Depois de três mordidas, aparece outro.

const BITES = [{ cx: 27, cy: 4, r: 4.2 }, { cx: 37, cy: 22, r: 4 }, { cx: 4, cy: 24, r: 4 }];

export function Gingerbread() {
  const [bites, setBites] = useState(0);
  const busy = useRef(false);
  useEffect(() => {
    if (bites < BITES.length) return;
    const t = window.setTimeout(() => setBites(0), 6000);
    return () => clearTimeout(t);
  }, [bites]);
  const click = () => {
    if (busy.current) return;
    busy.current = true;
    window.setTimeout(() => { busy.current = false; }, 2600);
    setBites((b) => Math.min(BITES.length, b + 1));
    xmasSfx.jingleBells();
  };
  return (
    <button type="button" className={`xm-cookie ${bites >= BITES.length ? 'eaten' : ''}`} title="Feliz Natal!" aria-label="Biscoito de Natal" onClick={click}>
      <svg viewBox="0 0 40 48" width="26" height="31">
        <defs>
          <mask id="xm-bites">
            <rect x="0" y="0" width="40" height="48" fill="#fff" />
            {BITES.slice(0, bites).map((b, i) => <circle key={i} cx={b.cx} cy={b.cy} r={b.r} fill="#000" />)}
          </mask>
        </defs>
        <g mask="url(#xm-bites)">
          <circle cx="20" cy="10" r="8.5" fill="#C47A3E" />
          <path d="M13 18 H27 L35 21.5 C38 23 37.5 27.5 34 27 L27 26 L28 33 L33.5 41 C35 44 31.5 46.5 29.5 44 L22.5 37 H17.5 L10.5 44 C8.5 46.5 5 44 6.5 41 L12 33 L13 26 L6 27 C2.5 27.5 2 23 5 21.5 Z" fill="#C47A3E" />
          <path d="M31 22.5 Q32.5 24.5 31 26.5 M9 22.5 Q7.5 24.5 9 26.5 M30 39.5 Q31.5 41.5 33 40.5 M10 39.5 Q8.5 41.5 7 40.5" stroke="#FFF4E6" strokeWidth="1.2" fill="none" strokeLinecap="round" />
          <circle cx="17" cy="9" r="1.2" fill="#3A2416" />
          <circle cx="23" cy="9" r="1.2" fill="#3A2416" />
          <path d="M16.5 12.5 Q20 15.5 23.5 12.5" stroke="#FFF4E6" strokeWidth="1.2" fill="none" strokeLinecap="round" />
          <circle cx="20" cy="22" r="1.6" fill="#E5383B" />
          <circle cx="20" cy="27" r="1.6" fill="#3DDC84" />
          <path d="M17.5 18.6 L20 20 L22.5 18.6" stroke="#FFF4E6" strokeWidth="1.1" fill="none" strokeLinecap="round" />
        </g>
      </svg>
    </button>
  );
}
