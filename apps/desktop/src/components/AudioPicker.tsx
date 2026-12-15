// Liga e desliga o áudio de cada app com a transmissão no ar, sem abrir a tela de escolha.
import { useEffect, useMemo, useState } from 'react';
import { api, type AudioApp, type HostReq } from '../api';
import { Check, Chevron, Speaker } from '../icons';
import { AppIcon, Meter } from './bits';
import { useDismiss } from './Social';

export function AudioPicker({ req, onChange }: { req: HostReq; onChange: (next: Pick<HostReq, 'audio' | 'excludePid'>) => void }) {
  const [open, setOpen] = useState(false);
  const [apps, setApps] = useState<AudioApp[]>([]);
  const ref = useDismiss<HTMLDivElement>(open, () => setOpen(false));

  useEffect(() => {
    if (!open) return;
    let alive = true;
    const tick = () => { api.listAudioApps().then((a) => alive && setApps(a)).catch(() => {}); };
    tick();
    const t = setInterval(tick, 700);
    return () => { alive = false; clearInterval(t); };
  }, [open]);

  const rows = useMemo(() => {
    const sorted = [...apps].sort((a, b) => a.name.localeCompare(b.name, 'pt-BR', { sensitivity: 'base' }));
    // App que fechou enquanto era transmitido continua na lista para poder ser desligado.
    const gone = req.audio.filter((a) => apps.length > 0 && !apps.some((x) => x.pid === a.pid))
      .map((a) => ({ pid: a.pid, name: `${a.name} (fechado)`, exe: '', icon: null, active: false, peak: 0 }));
    return [...sorted, ...gone];
  }, [apps, req.audio]);

  const toggle = (a: AudioApp) => {
    const on = req.audio.some((x) => x.pid === a.pid);
    onChange({ excludePid: null, audio: on ? req.audio.filter((x) => x.pid !== a.pid) : [...req.audio, { pid: a.pid, name: a.name, gain: 1 }] });
  };

  return (
    <div ref={ref} style={{ position: 'relative' }}>
      <button className={`audio-btn ${open ? 'open' : ''}`} title="Ligar ou desligar o áudio de um app sem parar a transmissão" onClick={() => setOpen((o) => !o)}>
        <Speaker />
        <span className="grow ellipsis">
          {req.excludePid !== null ? 'Todo o som do PC' : req.audio.length ? req.audio.map((a) => a.name).join(', ') : 'Escolher apps'}
        </span>
        <Chevron className="chev" />
      </button>
      {open && (
        <div className="menu audio-menu">
          {req.excludePid !== null && <div className="dim tiny" style={{ padding: '6px 10px' }}>Hoje vai todo o som do PC. Ao marcar um app, só os marcados são transmitidos.</div>}
          {rows.map((a) => {
            const on = req.audio.some((x) => x.pid === a.pid);
            return (
              <button key={a.pid} role="checkbox" aria-checked={on} onClick={() => toggle(a)}>
                <div className={`check ${on ? 'on' : ''}`}>{on && <Check />}</div>
                <AppIcon src={a.icon} name={a.name} size={18} />
                <div className="grow"><div className="ellipsis small">{a.name}</div><Meter peak={a.peak} /></div>
              </button>
            );
          })}
          {rows.length === 0 && <div className="faint small" style={{ padding: 10 }}>Procurando apps abertos…</div>}
        </div>
      )}
    </div>
  );
}
