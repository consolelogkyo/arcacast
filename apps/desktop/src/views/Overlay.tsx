// Indicador discreto que fica preso num canto da janela/tela transmitida (janela "overlay").
// Posição e aparência vêm dos Ajustes ("Aviso ao vivo").
// Nunca aparece para quem assiste (a janela é excluída da captura no Windows).
import { useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import { api, type JoinRequest, type OverlayCfg } from '../api';
import { Avatar } from '../components/bits';
import { isTauri } from '../mock';

interface OverlayState { viewers: number; names: string[]; pending: JoinRequest[]; cfg: OverlayCfg }
const DEFAULT: OverlayCfg = { enabled: true, position: 'top', style: 'auto', opacity: 100, notifyPeople: true };

export function Overlay() {
  const [st, setSt] = useState<OverlayState>({ viewers: 0, names: [], pending: [], cfg: DEFAULT });
  const [flash, setFlash] = useState<string | null>(null);
  const [expanded, setExpanded] = useState(true);
  const timer = useRef(0);

  // Expande por alguns segundos e depois vira só um ponto + contador.
  const wake = (msg: string | null) => {
    setFlash(msg);
    setExpanded(true);
    clearTimeout(timer.current);
    timer.current = window.setTimeout(() => { setExpanded(false); setFlash(null); }, 4500);
  };

  useEffect(() => {
    document.documentElement.classList.add('overlay');
    document.title = 'ArcaCast overlay';
    wake(null);
    if (!isTauri) {
      // Pré-visualização no navegador: #overlay (indicador) ou #overlay-req (pedido de entrada).
      setSt({ cfg: DEFAULT, viewers: 3, names: [], pending: location.hash === '#overlay-req' ? [{ id: 'x', name: 'Babi', color: '#C792EA' }] : [] });
      return;
    }
    const un1 = listen<OverlayState>('overlay-state', (e) => setSt(e.payload));
    const un2 = listen<{ type: string; name?: string }>('room', (e) => {
      const { type, name } = e.payload;
      if (type === 'joined') wake(`${name} entrou`);
      else if (type === 'left') wake(`${name} saiu`);
    });
    return () => { un1.then((f) => f()); un2.then((f) => f()); };
  }, []);

  const { position, style, opacity, notifyPeople } = st.cfg;
  const align = {
    justifyContent: position.endsWith('left') ? 'flex-start' : position.endsWith('right') ? 'flex-end' : 'center',
    alignItems: position.startsWith('bottom') ? 'flex-end' : 'flex-start',
  };
  // "Completo" fica sempre aberto; os outros abrem só para avisar quem entrou ou saiu.
  const people = notifyPeople ? flash : null;
  const open = style === 'full' || (style === 'auto' && expanded) || (people !== null && expanded);

  const req = st.pending[0];
  if (req) {
    return (
      <div className="ov" style={align}>
        <div className="ov-card">
          <Avatar nick={req.name} color={req.color} size={30} />
          <div className="grow">
            <div className="ellipsis" style={{ fontWeight: 600 }}>{req.name}</div>
            <div className="dim tiny">quer assistir{st.pending.length > 1 ? ` · +${st.pending.length - 1}` : ''}</div>
          </div>
          <button className="btn sm ghost" onClick={() => api.respondJoin(req.id, false)}>Recusar</button>
          <button className="btn sm primary" onClick={() => api.respondJoin(req.id, true)}>Aceitar</button>
        </div>
      </div>
    );
  }

  return (
    <div className="ov" style={align}>
      <div className={`ov-pill ${open ? '' : 'compact'} ${!open && style === 'dot' ? 'only-dot' : ''}`} style={{ opacity: opacity / 100 }} title="Você está transmitindo esta janela">
        <span className="dot" />
        {open ? (
          <>
            <span>AO VIVO</span>
            <span className="msg">{people ?? (st.viewers ? `${st.viewers} assistindo` : 'ninguém assistindo ainda')}</span>
          </>
        ) : (
          style !== 'dot' && <span>{st.viewers}</span>
        )}
      </div>
    </div>
  );
}
