import { getCurrentWindow } from '@tauri-apps/api/window';
import { Chat, Gear, Logo } from '../icons';
import { isTauri } from '../mock';
import { TitleLights, useChristmas } from './Christmas'; // TEMA DE NATAL

const win = () => getCurrentWindow();
const safe = (f: () => unknown) => () => { if (isTauri) void f(); };

export function TitleBar({
  status,
  onSettings,
  chats,
  onMockClose,
}: {
  status?: React.ReactNode;
  onSettings?: () => void;
  chats?: { open: boolean; unread: number; toggle: () => void };
  onMockClose?: () => void;
}) {
  const xmas = useChristmas(); // TEMA DE NATAL
  return (
    <div className="titlebar">
      <div className="brand" data-tauri-drag-region>
        <Logo /> ArcaCast
      </div>
      <div className="drag" data-tauri-drag-region onDoubleClick={safe(() => win().toggleMaximize())}>
        {xmas && <TitleLights /> /* TEMA DE NATAL */}
      </div>
      <div className="status">{status}</div>
      {chats && (
        <button className={`tb-icon tb-chat ${chats.open ? 'on' : ''}`} title="Conversas" aria-expanded={chats.open} onClick={chats.toggle}>
          <Chat />{chats.unread > 0 && <span className="unread">{chats.unread > 9 ? '9+' : chats.unread}</span>}
        </button>
      )}
      {onSettings && <button className="tb-icon" title="Ajustes" onClick={onSettings}><Gear /></button>}
      <button className="winbtn" title="Minimizar" onClick={safe(() => win().minimize())}>
        <svg viewBox="0 0 10 10"><path d="M0 5h10" stroke="currentColor" /></svg>
      </button>
      <button className="winbtn" title="Maximizar" onClick={safe(() => win().toggleMaximize())}>
        <svg viewBox="0 0 10 10"><rect x=".5" y=".5" width="9" height="9" fill="none" stroke="currentColor" /></svg>
      </button>
      <button
        className="winbtn close"
        title="Fechar"
        onClick={() => { if (isTauri) void win().close(); else onMockClose?.(); }}
      >
        <svg viewBox="0 0 10 10"><path d="M0 0l10 10M10 0L0 10" stroke="currentColor" /></svg>
      </button>
    </div>
  );
}
