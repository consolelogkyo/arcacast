// Chat da sala: some quando a sala acaba, nada fica salvo.
// Texto puro: link não é clicável (só dá para copiar), para ninguém ser levado a um site sem querer.
import { useEffect, useRef, useState } from 'react';
import type { RoomChatMsg } from '../api';
import { ArrowUp, Copy, Lock } from '../icons';
import { safeColor } from '../markScene';

const MAX_CHARS = 1000;
const URL_RE = /\bhttps?:\/\/[^\s<>"']+/gi;
/** Mensagens seguidas da mesma pessoa em até 2 min ficam juntas, sem repetir o nome. */
const GROUP_MS = 2 * 60_000;

const hour = (at: number) => new Date(at).toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit' });

export function RoomChat({
  messages, onSend, blocked, missing, notify,
}: {
  messages: RoomChatMsg[];
  onSend: (text: string) => Promise<void>;
  /** Por que não dá para usar o chat (versão antiga de quem criou a sala). */
  blocked: string | null;
  /** Pessoas na sala que não veem o chat (versão antiga). */
  missing: string[];
  notify: (msg: string, error?: boolean) => void;
}) {
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const listRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const stick = useRef(true);

  // Desce para a última mensagem, a não ser que a pessoa tenha subido para ler.
  useEffect(() => {
    const el = listRef.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [messages.length]);

  useEffect(() => { inputRef.current?.focus(); }, []);

  const send = async () => {
    const t = text.trim();
    if (!t || busy) return;
    setBusy(true);
    setError('');
    try {
      await onSend(t);
      setText('');
      stick.current = true;
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
      inputRef.current?.focus();
    }
  };

  const copy = async (url: string) => {
    await navigator.clipboard.writeText(url).catch(() => {});
    notify('Link copiado. Cole no navegador se confiar em quem mandou.');
  };

  return (
    <div className="room-chat">
      <div
        className="room-chat-list"
        ref={listRef}
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        <div className="chat-safe">
          <Lock width={12} />
          <span>Só quem está na sala vê. Nada fica salvo: o chat some quando a sala fechar.</span>
        </div>
        {missing.length > 0 && (
          <div className="faint tiny">{missing.join(', ')} {missing.length === 1 ? 'usa' : 'usam'} uma versão do ArcaCast sem chat e não {missing.length === 1 ? 'vê' : 'veem'} as mensagens.</div>
        )}
        {messages.length === 0 && !blocked && <div className="room-chat-empty faint small">Nenhuma mensagem ainda.</div>}
        {messages.map((m, i) => {
          const prev = messages[i - 1];
          const grouped = prev && prev.from === m.from && m.at - prev.at < GROUP_MS;
          const urls = [...new Set(m.text.match(URL_RE) ?? [])].slice(0, 3);
          return (
            <div key={i} className={`room-msg ${grouped ? 'grouped' : ''}`}>
              {!grouped && (
                <div className="room-msg-head">
                  <span className="room-msg-name" style={{ color: safeColor(m.color) }}>{m.mine ? 'Você' : m.name || 'Alguém'}</span>
                  <span className="faint tiny">{hour(m.at)}</span>
                </div>
              )}
              <div className="room-msg-text">{m.text}</div>
              {urls.map((u) => (
                <button key={u} className="room-msg-link" title={u} onClick={() => void copy(u)}>
                  <Copy width={12} /> <span className="ellipsis">Copiar link</span>
                </button>
              ))}
            </div>
          );
        })}
      </div>

      <div className="chat-foot">
        {blocked ? <div className="dim small">{blocked}</div> : (
          <>
            {error && <div className="small" style={{ color: 'var(--danger)' }}>{error}</div>}
            <div className="row" style={{ alignItems: 'flex-end' }}>
              <textarea
                ref={inputRef}
                className="input chat-input"
                rows={Math.min(4, text.split('\n').length)}
                maxLength={MAX_CHARS}
                placeholder="Mensagem para a sala"
                value={text}
                onChange={(e) => setText(e.target.value)}
                onKeyDown={(e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); void send(); } }}
              />
              <button className="chat-send" title="Enviar (Enter)" disabled={!text.trim() || busy} onClick={() => void send()}><ArrowUp /></button>
            </div>
            {text.length > MAX_CHARS - 100 && <div className="faint tiny">{text.length} de {MAX_CHARS}</div>}
          </>
        )}
      </div>
    </div>
  );
}
