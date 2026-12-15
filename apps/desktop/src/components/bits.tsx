// Peças visuais reaproveitadas pelas telas.
import { CONTENT_MODES, RESOLUTIONS, type ContentMode, type ResId } from '../api';
import { AvatarGlyph, parseAvatarToken } from '../avatars';

export function Avatar({ nick, color, size = 32 }: { nick: string; color: string; size?: number }) {
  const { hex, icon } = parseAvatarToken(color);
  return (
    <div
      className="avatar"
      style={{
        background: hex,
        width: size,
        height: size,
        fontSize: Math.round(size * 0.42),
        borderRadius: Math.round(size * 0.27),
      }}
    >
      {icon === 'letter' ? (nick.slice(0, 1).toUpperCase() || '?') : <AvatarGlyph icon={icon} sizePx={size} />}
    </div>
  );
}

export function AppIcon({ src, name, size = 20 }: { src: string | null; name: string; size?: number }) {
  if (src) return <img className="app-icon" src={src} width={size} height={size} alt="" style={{ width: size, height: size }} />;
  return <div className="app-icon ph" style={{ width: size, height: size }}>{name.slice(0, 1).toUpperCase()}</div>;
}

export function Meter({ peak }: { peak: number }) {
  return <div className={`meter ${peak > 0.01 ? 'hot' : ''}`}><div style={{ width: `${Math.min(100, peak * 140)}%` }} /></div>;
}

/** Seletor amigável para leigos: Navegação/Leitura, Games, Filmes. */
export function ContentModePicker({ value, onChange }: { value: ContentMode; onChange: (m: ContentMode) => void }) {
  return (
    <div className="mode-cards">
      {CONTENT_MODES.map((m) => (
        <button key={m.id} className={`tile mode-tile ${value === m.id ? 'on' : ''}`} onClick={() => onChange(m.id)}>
          <div className="a">{m.label}</div>
          <div className="b">{m.hint}</div>
        </button>
      ))}
    </div>
  );
}

/** Seletor limpo de resolução/qualidade mantido visível mesmo no modo simplificado. */
export function ResolutionPicker({ value, short, onChange }: { value: ResId; short?: boolean; onChange: (r: ResId) => void }) {
  return (
    <div className="seg full">
      {RESOLUTIONS.map((r) => (
        <button key={r.id} className={value === r.id ? 'on' : ''} onClick={() => onChange(r.id)}>
          {short ? r.label.split(' · ')[0] : r.label}
        </button>
      ))}
    </div>
  );
}

export function fmtDuration(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  return h > 0 ? `${h}:${pad(m)}:${pad(r)}` : `${pad(m)}:${pad(r)}`;
}
