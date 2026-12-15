// Status, conversa com contatos e confirmação de ações que não têm volta.
import { useEffect, useRef, useState, type ReactNode } from 'react';
import type { Availability, Chat, Contact } from '../api';
import { ArrowUp, Broadcast, Chat as ChatIcon, Chevron, Lock, Play, Trash, X } from '../icons';
import { Avatar } from './bits';

export const AVAILABILITY: { id: Availability; label: string; hint: string }[] = [
  { id: 'online', label: 'Online', hint: 'Seus amigos veem que você está por aqui' },
  { id: 'away', label: 'Ausente', hint: 'Longe do computador' },
  { id: 'busy', label: 'Ocupado', hint: 'Mensagens chegam sem som e sem piscar na barra de tarefas' },
  { id: 'offline', label: 'Offline', hint: 'Você vê todo mundo, mas aparece como desconectado' },
];

export const availabilityLabel = (a: Availability) => AVAILABILITY.find((x) => x.id === a)!.label;

/** Fecha um menu ao clicar fora dele ou apertar Esc. */
export function useDismiss<T extends HTMLElement>(open: boolean, close: () => void) {
  const ref = useRef<T>(null);
  const cb = useRef(close);
  cb.current = close;
  useEffect(() => {
    if (!open) return;
    const down = (e: MouseEvent) => { if (!ref.current?.contains(e.target as Node)) cb.current(); };
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') cb.current(); };
    window.addEventListener('mousedown', down);
    window.addEventListener('keydown', key);
    return () => { window.removeEventListener('mousedown', down); window.removeEventListener('keydown', key); };
  }, [open]);
  return ref;
}

export function StatusPicker({ value, onChange }: { value: Availability; onChange: (a: Availability) => void }) {
  const [open, setOpen] = useState(false);
  const ref = useDismiss<HTMLDivElement>(open, () => setOpen(false));
  return (
    <div ref={ref} style={{ position: 'relative' }}>
      <button className={`status-btn ${open ? 'open' : ''}`} title="Mudar seu status" onClick={() => setOpen((o) => !o)}>
        <span className={`dot ${value}`} /> <span className="grow">{availabilityLabel(value)}</span> <Chevron />
      </button>
      {open && (
        <div className="menu" style={{ left: 0, right: 0, top: 36 }}>
          {AVAILABILITY.map((a) => (
            <button key={a.id} onClick={() => { onChange(a.id); setOpen(false); }}>
              <span className={`dot ${a.id}`} style={{ marginTop: 5 }} />
              <div><div>{a.label}</div><div className="d">{a.hint}</div></div>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export function ConfirmModal({
  title, children, confirm, onConfirm, onCancel,
}: {
  title: string;
  children: ReactNode;
  confirm: ReactNode;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  useEffect(() => {
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') onCancel(); };
    window.addEventListener('keydown', key);
    return () => window.removeEventListener('keydown', key);
  }, [onCancel]);
  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onCancel()}>
      <div className="panel modal modal-anim" role="alertdialog" aria-label={title}>
        <div className="modal-head">
          <h2>{title}</h2>
          <button className="icon-btn" title="Fechar" onClick={onCancel}><X /></button>
        </div>
        <div className="section">
          {children}
          <div className="row" style={{ marginTop: 6 }}>
            {/* O foco começa em "Cancelar": Enter por engano não confirma. */}
            <button className="btn grow" autoFocus onClick={onCancel}>Cancelar</button>
            <button className="btn danger grow" onClick={onConfirm}>{confirm}</button>
          </div>
        </div>
      </div>
    </div>
  );
}

const MAX_CHARS = 1000;
const hour = (at: number) => new Date(at).toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit' });

const clock = (at: number) => (new Date(at).toDateString() === new Date().toDateString()
  ? hour(at) : new Date(at).toLocaleDateString('pt-BR', { day: '2-digit', month: '2-digit' }));

/** Convite para a sala: o código vai no texto e vira um botão do outro lado (nunca um link). */
const INVITE = /\bARCA-[a-z0-9]{40,64}\b/i;
export const inviteText = (roomCode: string) => `Entra aqui na transmissão! ${roomCode}`;

/** Dá para conversar? Só com quem já aceitou o pedido de amizade. */
const canChat = (c: Contact) => !c.pending && !c.awaiting;

function statusLine(c: Contact) {
  if (c.live) return c.streams > 0 ? 'Ao vivo agora' : 'Numa sala';
  return c.online ? availabilityLabel(c.availability ?? 'online') : 'Offline';
}

function Face({ c, size }: { c: Contact; size: number }) {
  return (
    <span className="face">
      <Avatar nick={c.nick} color={c.color} size={size} />
      <span className={`dot ${c.online ? c.availability ?? 'online' : 'offline'}`} />
    </span>
  );
}

/** Conversas, no canto da janela: todos os contatos de um lado, a conversa aberta do outro. */
export function ChatDock({
  contacts, chats, selected, myAvailability, roomCode, onSelect, onSend, onInvite, onJoin, onClear, onClose,
}: {
  contacts: Contact[];
  chats: Record<string, Chat>;
  selected: string | null;
  myAvailability: Availability;
  /** Sala em que estou agora (para não oferecer entrar nela de novo). */
  roomCode: string | null;
  onSelect: (id: string) => void;
  onSend: (id: string, text: string) => Promise<void>;
  onInvite: (c: Contact) => Promise<void>;
  onJoin: (code: string) => void;
  onClear: (id: string) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = useState('');
  const q = query.trim().toLocaleLowerCase('pt-BR');
  const people = contacts.filter(canChat).filter((c) => !q || c.nick.toLocaleLowerCase('pt-BR').includes(q));
  const last = (c: Contact) => chats[c.id]?.messages.at(-1);
  const talking = people.filter((c) => last(c)).sort((a, b) => last(b)!.at - last(a)!.at);
  const others = people.filter((c) => !last(c))
    .sort((a, b) => Number(b.online) - Number(a.online) || a.nick.localeCompare(b.nick, 'pt-BR', { sensitivity: 'base' }));
  const current = contacts.find((c) => c.id === selected && canChat(c));

  const row = (c: Contact) => {
    const m = last(c);
    const unread = chats[c.id]?.unread ?? 0;
    return (
      <button key={c.id} className={`chat-person ${c.id === selected ? 'on' : ''} ${c.online ? '' : 'off'}`} onClick={() => onSelect(c.id)}>
        <Face c={c} size={30} />
        <span className="grow">
          <span className="row" style={{ gap: 6 }}>
            <span className={`ellipsis grow chat-nick ${unread ? 'new' : ''}`}>{c.nick}</span>
            {m && <span className="faint chat-time">{clock(m.at)}</span>}
          </span>
          <span className="row" style={{ gap: 6 }}>
            <span className="ellipsis grow chat-last">{m ? `${m.mine ? 'Você: ' : ''}${m.text.replace(INVITE, '').trim()}` : statusLine(c)}</span>
            {unread > 0 && <span className="count">{unread > 99 ? '99+' : unread}</span>}
          </span>
        </span>
      </button>
    );
  };

  return (
    <div className="panel chat-dock modal-anim">
      <aside className="chat-people">
        <div className="chat-people-head">Conversas</div>
        <input className="input chat-search" placeholder="Buscar contato" value={query} onChange={(e) => setQuery(e.target.value)} />
        <div className="chat-people-list">
          {talking.map(row)}
          {others.length > 0 && <div className="label chat-group">{talking.length ? 'Outros contatos' : 'Contatos'}</div>}
          {others.map(row)}
          {people.length === 0 && (
            <div className="faint small" style={{ padding: 10 }}>{q ? 'Ninguém com esse nome.' : 'Seus contatos aparecem aqui.'}</div>
          )}
        </div>
      </aside>
      {current ? (
        <Conversation
          key={current.id}
          contact={current}
          chat={chats[current.id]}
          myAvailability={myAvailability}
          roomCode={roomCode}
          onSend={(text) => onSend(current.id, text)}
          onInvite={() => onInvite(current)}
          onJoin={onJoin}
          onClear={() => onClear(current.id)}
          onClose={onClose}
        />
      ) : (
        <section className="chat-talk">
          <div className="chat-head"><div className="grow" /><button className="icon-btn sm" title="Fechar conversas" onClick={onClose}><X /></button></div>
          <div className="chat-none">
            <ChatIcon width={26} />
            <span>Escolha um contato para conversar.</span>
          </div>
        </section>
      )}
    </div>
  );
}

/** O texto é sempre mostrado como texto puro; só o convite de sala vira botão. */
function Conversation({
  contact, chat, myAvailability, roomCode, onSend, onInvite, onJoin, onClear, onClose,
}: {
  contact: Contact;
  chat?: Chat;
  myAvailability: Availability;
  roomCode: string | null;
  onSend: (text: string) => Promise<void>;
  onInvite: () => Promise<void>;
  onJoin: (code: string) => void;
  onClear: () => void;
  onClose: () => void;
}) {
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const messages = chat?.messages ?? [];
  const theirRoom = contact.live ? contact.roomCode ?? contact.code : null;

  useEffect(() => { listRef.current?.scrollTo({ top: listRef.current.scrollHeight }); }, [messages.length]);
  useEffect(() => { inputRef.current?.focus(); }, []);

  const blocked = !contact.online ? `${contact.nick} está offline. Como não há servidor guardando mensagens, só dá para conversar com os dois online.`
    : !contact.availability ? `${contact.nick} ainda está numa versão do ArcaCast sem mensagens. Quando atualizar, vocês conversam por aqui.`
      : myAvailability === 'offline' ? 'Você está aparecendo como Offline. Mude seu status para conversar.'
        : null;

  const run = async (f: () => Promise<void>) => {
    if (busy || blocked) return;
    setBusy(true);
    setError(null);
    try {
      await f();
    } catch (e) {
      setError(String(e).replace(/^Error: /, ''));
    } finally {
      setBusy(false);
      inputRef.current?.focus();
    }
  };
  const send = () => {
    const t = text.trim();
    if (t) void run(async () => { await onSend(t); setText(''); });
  };

  return (
    <section className="chat-talk">
      <div className="chat-head">
        <Face c={contact} size={30} />
        <div className="grow">
          <div className="ellipsis" style={{ fontWeight: 600 }}>{contact.nick}</div>
          <div className="tiny dim ellipsis">{statusLine(contact)}</div>
        </div>
        {theirRoom && theirRoom !== roomCode && (
          <button className="btn sm" onClick={() => onJoin(theirRoom)}><Play /> {contact.streams > 0 ? 'Assistir' : 'Entrar na sala'}</button>
        )}
        {messages.length > 0 && <button className="icon-btn sm" title="Apagar esta conversa do seu PC" onClick={onClear}><Trash /></button>}
        <button className="icon-btn sm" title="Fechar conversas" onClick={onClose}><X /></button>
      </div>

      <div className="chat-list" ref={listRef}>
        <div className="chat-safe">
          <Lock width={12} />
          <span>As mensagens vão criptografadas direto para o PC de {contact.nick}. Não ficam salvas: somem ao fechar o ArcaCast.</span>
        </div>
        {messages.map((m, i) => {
          const code = m.text.match(INVITE)?.[0];
          const plain = code ? m.text.replace(code, '').trim() : m.text;
          return (
            <div key={i} className={`chat-msg ${m.mine ? 'mine' : ''}`}>
              {plain && <div className="bubble">{plain}</div>}
              {code && !m.mine && code !== roomCode && (
                <button className="btn sm primary" onClick={() => onJoin(code)}><Play /> Entrar na sala</button>
              )}
              <span className="faint tiny">{hour(m.at)}</span>
            </div>
          );
        })}
      </div>

      <div className="chat-foot">
        {blocked ? <div className="dim small">{blocked}</div> : (
          <>
            {error && <div className="small" style={{ color: 'var(--danger)' }}>{error}</div>}
            {roomCode && theirRoom !== roomCode && (
              <button className="btn sm chat-invite" disabled={busy} onClick={() => void run(onInvite)}>
                <Broadcast /> Chamar para a sala
              </button>
            )}
            <div className="row" style={{ alignItems: 'flex-end' }}>
              <textarea
                ref={inputRef}
                className="input chat-input"
                rows={Math.min(4, text.split('\n').length)}
                maxLength={MAX_CHARS}
                placeholder={`Mensagem para ${contact.nick}`}
                value={text}
                onChange={(e) => setText(e.target.value)}
                onKeyDown={(e) => { if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send(); } }}
              />
              <button className="chat-send" title="Enviar (Enter)" disabled={!text.trim() || busy} onClick={send}><ArrowUp /></button>
            </div>
            {text.length > MAX_CHARS - 100 && <div className="faint tiny">{text.length} de {MAX_CHARS}</div>}
          </>
        )}
      </div>
    </section>
  );
}
