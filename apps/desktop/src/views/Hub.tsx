import { useEffect, useRef, useState } from 'react';
import type { AppInfo, Availability, Chat as ChatLog, Contact, FriendRequest } from '../api';
import { AVATAR_ICONS, AvatarGlyph, formatAvatarToken, parseAvatarToken, type AvatarIconId } from '../avatars';
import { Avatar } from '../components/bits';
import { StatusPicker, availabilityLabel } from '../components/Social';
import { Broadcast, Chat, Copy, Pencil, Play, Refresh, Sparkle, Trash, UserPlus, Users } from '../icons';
import { Gingerbread, useChristmas } from '../components/Christmas'; // TEMA DE NATAL

const COLORS = ['#FF5500', '#E8E9EC', '#6EA8FE', '#7EE0B5', '#F2C94C', '#C792EA', '#FF7A90'];

interface Props {
  info: AppInfo;
  booted: boolean;
  contacts: Contact[];
  requests: FriendRequest[];
  onRespondRequest: (r: FriendRequest, accept: boolean) => void;
  inRoom: boolean;
  live: boolean;
  onProfile: (nick: string, colorToken: string) => void;
  onStartStream: () => void;
  onCreateRoom: () => void;
  onReturnRoom: () => void;
  onJoinRoom: (code: string) => void;
  onAddContact: (code: string, nick: string) => Promise<void>;
  onRemoveContact: (c: Contact) => void;
  availability: Availability;
  onAvailability: (a: Availability) => void;
  chats: Record<string, ChatLog>;
  onOpenChat: (id: string) => void;
  notify: (msg: string, error?: boolean) => void;
  version: string;
  notesUnseen: boolean;
  onShowNotes: () => void;
}

export function Hub({
  info, booted, contacts, requests, onRespondRequest, inRoom, live, onProfile, onStartStream, onCreateRoom, onReturnRoom, onJoinRoom, onAddContact, onRemoveContact, notify,
  version, notesUnseen, onShowNotes, availability, onAvailability, chats, onOpenChat,
}: Props) {
  const xmas = useChristmas(); // TEMA DE NATAL
  const [nick, setNick] = useState(info.profile.nick);
  const [editingAvatar, setEditingAvatar] = useState(false);
  const [joinCode, setJoinCode] = useState('');
  const [adding, setAdding] = useState(false);
  const [newCode, setNewCode] = useState('');
  const [newNick, setNewNick] = useState('');
  const cardRef = useRef<HTMLDivElement>(null);

  const { hex: currentHex, icon: currentIcon } = parseAvatarToken(info.profile.color);

  // Fecha o editor de ícone/cor ao clicar fora do cartão de perfil.
  useEffect(() => {
    if (!editingAvatar) return;
    const onDown = (e: MouseEvent) => {
      if (cardRef.current && !cardRef.current.contains(e.target as Node)) {
        setEditingAvatar(false);
      }
    };
    window.addEventListener('mousedown', onDown);
    return () => window.removeEventListener('mousedown', onDown);
  }, [editingAvatar]);

  const selectColor = (hex: string) => {
    onProfile(nick.trim() || info.profile.nick, formatAvatarToken(hex, currentIcon));
  };

  const selectIcon = (icon: AvatarIconId) => {
    onProfile(nick.trim() || info.profile.nick, formatAvatarToken(currentHex, icon));
  };

  const copy = async () => {
    await navigator.clipboard.writeText(info.code);
    notify('Seu código foi copiado. Mande para um amigo no Discord.');
  };

  const sorted = [...contacts].sort((a, b) => rank(b) - rank(a) || a.nick.localeCompare(b.nick));
  const online = contacts.filter((c) => c.online).length;

  return (
    <div className={`hub ${booted ? 'hub-enter' : 'hub-hidden'}`}>
      <aside className="hub-side">
        <div ref={cardRef} className="panel me-card stagger-1">
          <div className="row" style={{ gap: 10 }}>
            <button
              type="button"
              className={`avatar-edit-btn ${editingAvatar ? 'open' : ''}`}
              title="Clique para personalizar ícone e cor do perfil"
              onClick={() => setEditingAvatar((v) => !v)}
            >
              <Avatar nick={nick || '?'} color={info.profile.color} size={44} />
              <span className="edit-badge" aria-hidden="true"><Pencil /></span>
            </button>

            <input
              className="input grow"
              value={nick}
              maxLength={24}
              title="Seu apelido"
              onChange={(e) => setNick(e.target.value)}
              onBlur={() => nick.trim() && nick !== info.profile.nick && onProfile(nick.trim(), info.profile.color)}
              onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
            />
          </div>

          <StatusPicker value={availability} onChange={onAvailability} />

          {editingAvatar && (
            <div className="avatar-drawer modal-anim">
              <div className="section-head">
                <span className="label">Cor e ícone do perfil</span>
                <button className="btn sm ghost" style={{ height: 22, padding: '0 7px', fontSize: 11 }} onClick={() => setEditingAvatar(false)}>
                  Pronto
                </button>
              </div>
              <div className="colors">
                {COLORS.map((c) => (
                  <button
                    key={c}
                    title="Cor do perfil"
                    className={c === currentHex ? 'on' : ''}
                    style={{ background: c }}
                    onClick={() => selectColor(c)}
                  />
                ))}
              </div>
              <div className="avatar-grid">
                {AVATAR_ICONS.map((item) => (
                  <button
                    key={item.id}
                    title={item.label}
                    className={`avatar-pick ${currentIcon === item.id ? 'on' : ''}`}
                    onClick={() => selectIcon(item.id)}
                  >
                    {item.id === 'letter'
                      ? <span style={{ fontWeight: 700, fontSize: 12 }}>{(nick || '?').slice(0, 1).toUpperCase()}</span>
                      : <AvatarGlyph icon={item.id} sizePx={24} />}
                  </button>
                ))}
              </div>
            </div>
          )}

          <div className="col" style={{ gap: 6 }}>
            <div className="label">Seu código</div>
            <div className="code-box">
              <div className="code" title={info.code}>{info.code}</div>
              <button className="btn sm" onClick={copy}><Copy /> Copiar</button>
            </div>
          </div>
        </div>

        <div className="panel hero-cta stagger-2">
          {inRoom ? (
            <>
              <button className="btn primary lg block" onClick={onReturnRoom}>
                <Broadcast /> {live ? 'Voltar para a sala (Ao vivo)' : 'Voltar para a sala'}
              </button>
              <p>Você já está conectado em uma sala ativa.</p>
            </>
          ) : (
            <>
              <button className="btn primary lg block" onClick={onStartStream}>
                <Broadcast /> Transmitir tela
              </button>
              <button className="btn block" onClick={onCreateRoom}>
                <Users /> Criar sala em grupo
              </button>
              <p>Qualquer amigo na sala pode puxar a transmissão — com suporte a até 2 telas simultâneas.</p>
            </>
          )}
        </div>

        <div className="panel stagger-3" style={{ padding: 14, display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div className="label">Entrar em sala por código</div>
          <div className="row">
            <input className="input mono grow" placeholder="ARCA-…" value={joinCode} onChange={(e) => setJoinCode(e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && joinCode.trim() && onJoinRoom(joinCode.trim())} />
            <button className="btn" disabled={!joinCode.trim()} onClick={() => onJoinRoom(joinCode.trim())}><Play /> Entrar</button>
          </div>
        </div>

        <div className="hub-foot stagger-3">
          <button className="notes-btn" onClick={onShowNotes} title="O que mudou nesta versão">
            <Sparkle width={14} /> Novidades
            {notesUnseen && <span className="notes-dot" aria-label="novidade não vista" />}
          </button>
          {xmas && ( /* TEMA DE NATAL */
            <span className="xmas-greet">
              <Gingerbread />
              Boas festas!
            </span>
          )}
          <span className="app-version">ArcaCast v{version}</span>
        </div>
      </aside>

      <section className="hub-main stagger-2">
        <div className="contacts-head">
          <div>
            <div style={{ fontSize: 16, fontWeight: 600 }}>Contatos</div>
            <div className="dim small">{online} online de {contacts.length}</div>
          </div>
          <button className="btn" onClick={() => setAdding((v) => !v)}><UserPlus /> Adicionar amigo</button>
        </div>

        {adding && (
          <div className="panel modal-anim" style={{ padding: 12, display: 'flex', gap: 8 }}>
            <input className="input mono grow" placeholder="Código do amigo (ARCA-…)" value={newCode} onChange={(e) => setNewCode(e.target.value)} autoFocus />
            <input className="input" style={{ width: 150, flex: 'none' }} placeholder="Apelido (opcional)" value={newNick} onChange={(e) => setNewNick(e.target.value)} />
            <button className="btn primary" disabled={!newCode.trim()} onClick={async () => {
              await onAddContact(newCode.trim(), newNick.trim());
              setNewCode(''); setNewNick(''); setAdding(false);
            }}>Enviar pedido</button>
          </div>
        )}

        {requests.length > 0 && (
          <div className="friend-requests modal-anim">
            <div className="label">Pedidos de amizade · {requests.length}</div>
            {requests.map((r) => (
              <div key={r.id} className="contact request-row">
                <Avatar nick={r.nick} color={r.color} size={34} />
                <div className="meta">
                  <div className="name ellipsis">{r.nick}</div>
                  <div className="sub">Quer ser seu contato no ArcaCast</div>
                </div>
                <div className="actions">
                  <button className="btn sm ghost" onClick={() => onRespondRequest(r, false)}>Recusar</button>
                  <button className="btn sm primary" onClick={() => onRespondRequest(r, true)}>Aceitar</button>
                </div>
              </div>
            ))}
          </div>
        )}

        {contacts.length === 0 && !adding && (
          <div className="empty">
            Nenhum contato ainda.<br />
            Copie seu código e mande para os membros do seu Discord. Quem colar o código em <b>Adicionar amigo</b> te envia um pedido.<br />
            <span className="faint small">Quando um aceita o pedido do outro, os dois se veem online e entram nas salas com 1 clique.</span>
          </div>
        )}

        <div className="contacts-list">
          {sorted.map((c, idx) => {
            const hasStream = c.streams > 0;
            const unread = chats[c.id]?.unread ?? 0;
            const status = c.availability ?? 'online';
            return (
              <div key={c.id} className="contact" style={{ animationDelay: `${Math.min(idx * 35, 250)}ms` }}>
                <Avatar nick={c.nick} color={c.color} size={34} />
                <div className="meta">
                  <div className="row">
                    <span className="name ellipsis">{c.nick}</span>
                    {c.live && (
                      <span className={hasStream ? 'live-badge' : 'chip accent'}>
                        {hasStream ? (c.streams > 1 ? `AO VIVO · ${c.streams} TELAS` : 'AO VIVO') : 'EM SALA'}
                      </span>
                    )}
                  </div>
                  <div className="sub row">
                    <span className={`dot ${c.live ? 'live' : c.online ? status : 'offline'}`} />
                    <span className="ellipsis">
                      {c.live
                        ? `${c.live}${c.viewers ? ` · ${c.viewers} na sala` : ''}`
                        : c.online
                          ? `${availabilityLabel(status)}${c.direct ? ' · P2P' : ''}`
                          : c.awaiting
                            ? `Pedido entregue · aguardando ${c.nick} aceitar`
                            : c.pending
                              ? 'Pedido enviado · chega quando vocês dois estiverem com o ArcaCast aberto'
                              : 'Offline'}
                    </span>
                  </div>
                </div>
                <div className="actions">
                  <button className="icon-btn" title={`Remover ${c.nick} dos contatos`} onClick={() => onRemoveContact(c)}><Trash /></button>
                  {(c.pending || c.awaiting) && (
                    <button className="icon-btn" title="Pedir amizade de novo" onClick={() => void onAddContact(c.code, c.nick)}><Refresh /></button>
                  )}
                  {(c.online || unread > 0 || chats[c.id]) && (
                    <button className={`icon-btn chat-btn ${unread ? 'has-unread' : ''}`} title={`Conversar com ${c.nick}`} onClick={() => onOpenChat(c.id)}>
                      <Chat />{unread > 0 && <span className="unread">{unread > 9 ? '9+' : unread}</span>}
                    </button>
                  )}
                  {c.live && (
                    <button className="btn primary sm" onClick={() => onJoinRoom(c.roomCode ?? c.code)}>
                      <Play /> {hasStream ? 'Assistir' : 'Entrar'}
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </section>
    </div>
  );
}

function rank(c: Contact) {
  return c.live ? (c.streams > 0 ? 3 : 2) : c.online ? 1 : 0;
}
