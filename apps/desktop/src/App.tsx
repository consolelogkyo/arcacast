import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import {
  api, type AppInfo, type Availability, type Chat, type Contact, type Prefs, type FriendRequest, type HostReq, type Policy, type UpdateInfo,
} from './api';
import { probeSupportedCodecs } from './player';
import { sfx } from './sfx';
import { isTauri } from './mock';
import { TitleBar } from './components/TitleBar';
import { Settings } from './components/Settings';
import { ChatDock, ConfirmModal, inviteText } from './components/Social';
import { CloseModal } from './components/CloseModal';
import { UpdateModal } from './components/UpdateModal';
import { CreateRoomModal, JoinPasswordModal, NotesModal } from './components/Modals';
import { RELEASE_NOTES } from './releaseNotes';
import { BootSplash, BOOT_REVEAL_MS, BOOT_TOTAL_MS } from './components/BootSplash';
import { ChristmasSplash, SleighFlyby, Snow, useChristmas } from './components/Christmas'; // TEMA DE NATAL
import { Broadcast, Trash } from './icons';
import { Hub } from './views/Hub';
import { Setup } from './views/Setup';
import { Room } from './views/Room';

type View =
  | { kind: 'hub' }
  | { kind: 'joining'; label: string }
  | { kind: 'setup' }
  | { kind: 'room'; directFallbackCode?: string | null; animKey: number };

interface Toast { id: number; msg: string; error?: boolean; action?: { label: string; run: () => void } }
/** Escolha de tela e áudio aberta por cima da sala, que continua montada (nada para de transmitir nem de tocar). */
interface Editor { mode: 'new' | 'edit'; commonCodecs?: ('h264' | 'hevc' | 'av1')[] }

export default function App() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [booting, setBooting] = useState(true);
  const xmas = useChristmas(); // TEMA DE NATAL
  const splash = xmas ? <ChristmasSplash /> : <BootSplash />;
  const [hubReady, setHubReady] = useState(false);
  const [contacts, setContacts] = useState<Contact[]>([]);
  const [view, setView] = useState<View>({ kind: 'hub' });
  const [inRoom, setInRoom] = useState(false);
  const [settings, setSettings] = useState(false);
  const [closePrompt, setClosePrompt] = useState(false);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [requests, setRequests] = useState<FriendRequest[]>([]);
  const [hostReq, setHostReq] = useState<HostReq | null>(null);
  const [startedAt, setStartedAt] = useState(0);
  const [windowVisible, setWindowVisible] = useState(true);
  // Atualização disponível no GitHub; `updateOpen` = modal aberto ('auto' instala ao fim da contagem).
  const [update, setUpdate] = useState<UpdateInfo | null>(null);
  const [updateOpen, setUpdateOpen] = useState<'auto' | 'manual' | null>(null);
  const [updatePostponed, setUpdatePostponed] = useState(false);
  const [autoUpdate, setAutoUpdate] = useState(true);
  const [createRoomOpen, setCreateRoomOpen] = useState(false);
  const [editor, setEditor] = useState<Editor | null>(null);
  const [prefs, setPrefs] = useState<Prefs>({
    availability: 'online', autoAwayMin: 10, overlay: { enabled: true, position: 'top', style: 'auto', opacity: 100, notifyPeople: true },
  });
  const [chats, setChats] = useState<Record<string, Chat>>({});
  const [chatOpen, setChatOpen] = useState(false);
  const [chatWith, setChatWith] = useState<string | null>(null);
  const [roomCode, setRoomCode] = useState<string | null>(null);
  const [leavingFor, setLeavingFor] = useState<string | null>(null);
  const [removing, setRemoving] = useState<Contact | null>(null);
  const [passwordPrompt, setPasswordPrompt] = useState<{ code: string; wrong: boolean } | null>(null);
  const [notesOpen, setNotesOpen] = useState(false);
  // Bolinha em "Novidades" até a pessoa abrir as notas da versão atual.
  const [notesSeen, setNotesSeen] = useState(() => {
    try { return localStorage.getItem('arca.notes.seen') === RELEASE_NOTES[0]?.version; } catch { return true; }
  });
  const openNotes = () => {
    setNotesOpen(true);
    setNotesSeen(true);
    try { localStorage.setItem('arca.notes.seen', RELEASE_NOTES[0]?.version ?? ''); } catch { /* ignore */ }
  };

  const notify = useCallback((msg: string, error?: boolean, action?: Toast['action']) => {
    if (error) sfx.error();
    const id = Date.now() + Math.random();
    setToasts((t) => [...t.slice(-2), { id, msg, error, action }]);
    window.setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), action ? 7000 : 4000);
  }, []);

  const refreshContacts = useCallback(() => {
    if (!document.hidden) api.listContacts().then(setContacts).catch(() => {});
  }, []);

  const refreshChats = useCallback(() => { api.listChats().then(setChats).catch(() => {}); }, []);

  const openChat = useCallback((id: string) => {
    setChatOpen(true);
    setChatWith(id);
    void api.readChat(id).then(refreshChats).catch(() => {});
  }, [refreshChats]);

  // O aviso de mensagem só lê o estado atual (contatos, conversa aberta, status) na hora em que ela chega.
  const now = useRef({ contacts, chatWith, prefs });
  now.current = { contacts, chatWith: chatOpen ? chatWith : null, prefs };
  const onChatEvent = useCallback((id: string, incoming: boolean) => {
    const { contacts: list, chatWith: open, prefs: p } = now.current;
    if (!incoming) return refreshChats();
    if (open === id && !document.hidden) return void api.readChat(id).then(refreshChats).catch(() => {});
    refreshChats();
    if (p.availability === 'busy') return;
    sfx.message();
    // Só o nome: a tela pode estar sendo compartilhada.
    const nick = list.find((c) => c.id === id)?.nick ?? 'Um contato';
    notify(`${nick} mandou uma mensagem.`, false, { label: 'Abrir', run: () => openChat(id) });
  }, [notify, openChat, refreshChats]);

  const changeAvailability = useCallback((availability: Availability) => {
    setPrefs((p) => ({ ...p, availability }));
    api.setAvailability(availability).catch((e) => notify(String(e), true));
  }, [notify]);

  const refreshRequests = useCallback(() => {
    api.listFriendRequests().then(setRequests).catch(() => {});
  }, []);

  const respondRequest = useCallback(async (r: FriendRequest, accept: boolean) => {
    setRequests((x) => x.filter((y) => y.id !== r.id));
    try {
      await api.respondFriendRequest(r.id, accept);
      if (accept) notify(`${r.nick} agora é seu contato. Vocês aparecem online um para o outro.`);
    } catch (e) {
      notify(String(e), true);
    }
    refreshContacts();
    refreshRequests();
  }, [notify, refreshContacts, refreshRequests]);

  useEffect(() => {
    const reduced = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
    // O Hub começa a entrar quando a íris abre; o splash sai da árvore no fim.
    const revealTimer = window.setTimeout(() => setHubReady(true), reduced ? 200 : BOOT_REVEAL_MS);
    const bootTimer = window.setTimeout(() => setBooting(false), reduced ? 550 : BOOT_TOTAL_MS);
    api.appInfo().then(setInfo);
    api.getPrefs().then((p) => p && setPrefs(p)).catch(() => {});
    refreshChats();
    probeSupportedCodecs().then((c) => api.setDecoders(c)).catch(() => {});
    refreshContacts();
    refreshRequests();
    const t = setInterval(refreshContacts, 5000);
    if (!isTauri) return () => { clearTimeout(revealTimer); clearTimeout(bootTimer); clearInterval(t); };

    const un1 = listen('contact', () => refreshContacts());
    const un2 = listen<FriendRequest>('friend-request', (e) => {
      sfx.request();
      setRequests((r) => (r.some((x) => x.id === e.payload.id) ? r : [...r, e.payload]));
    });
    const un3 = listen<boolean>('window-visibility', (e) => setWindowVisible(e.payload));
    const un4 = listen<string>('room-closed', (e) => {
      sfx.roomLeave();
      setInRoom(false);
      setHostReq(null);
      setEditor(null);
      setView({ kind: 'hub' });
      if (e.payload) notify(e.payload);
    });
    const un5 = listen('room-pending', () => {
      setView({ kind: 'joining', label: 'Pedido enviado. Aguardando o anfitrião aceitar sua entrada na sala…' });
    });
    const un7 = listen<{ id: string; incoming: boolean }>('chat', (e) => onChatEvent(e.payload.id, e.payload.incoming));
    const un6 = listen('close-requested', () => {
      setClosePrompt(true);
    });

    return () => {
      clearTimeout(revealTimer);
      clearTimeout(bootTimer);
      un1.then((f) => f());
      un2.then((f) => f());
      un3.then((f) => f());
      un4.then((f) => f());
      un5.then((f) => f());
      un6.then((f) => f());
      un7.then((f) => f());
      clearInterval(t);
    };
  }, [refreshContacts, refreshRequests, refreshChats, onChatEvent, notify]);

  // Procura atualização ao abrir (depois da abertura) e a cada 4 h; nunca incomoda se estiver offline.
  useEffect(() => {
    api.getAutoUpdate().then(setAutoUpdate).catch(() => {});
    const check = () => { api.checkUpdate().then((u) => u && setUpdate(u)).catch(() => {}); };
    const first = window.setTimeout(check, 6000);
    const every = window.setInterval(check, 4 * 60 * 60 * 1000);
    return () => { clearTimeout(first); clearInterval(every); };
  }, []);

  // Atualização automática só fora de sala: no meio de uma transmissão ela derrubaria todo mundo.
  useEffect(() => {
    if (update && autoUpdate && !updatePostponed && !inRoom && !updateOpen) setUpdateOpen('auto');
  }, [update, autoUpdate, updatePostponed, inRoom, updateOpen]);

  const checkUpdateNow = async () => {
    try {
      const u = await api.checkUpdate();
      if (u) {
        setUpdate(u);
        setUpdateOpen('manual');
      } else {
        notify('Você já está na versão mais recente do ArcaCast.');
      }
    } catch (e) {
      notify(String(e), true);
    }
  };

  // Código da sala atual, para os convites da conversa.
  useEffect(() => {
    if (!inRoom) return setRoomCode(null);
    if (chatOpen) api.roomStatus().then((r) => setRoomCode(r?.roomCode ?? null)).catch(() => {});
  }, [inRoom, chatOpen, view]);

  // Feedback sonoro e visual de eventos da sala (entradas, saídas, pedidos, fallback de codec).
  useEffect(() => {
    if (!isTauri || !inRoom) return;
    const un = listen<{ type: string; name?: string; reason?: string }>('room', (e) => {
      const { type, name, reason } = e.payload;
      if (type === 'joined') {
        sfx.peerJoin();
        notify(`${name} entrou na sala`);
      } else if (type === 'left') {
        sfx.peerLeave();
        notify(`${name} saiu da sala`);
      } else if (type === 'request') {
        sfx.request();
        notify(`${name} pediu para entrar na sala`);
      } else if (type === 'codec-fallback') {
        notify(`Codec ajustado automaticamente para H.264 (compatibilidade com ${name})`);
      } else if (type === 'stream-rejected') {
        setHostReq(null);
        setEditor(null);
        notify(reason ?? 'Limite de transmissões na sala atingido', true);
      }
    });
    return () => { un.then((f) => f()); };
  }, [inRoom, notify]);

  // O splash fica na mesma posição da árvore nos dois retornos para não reiniciar a animação
  // quando `appInfo` chega.
  if (!info) return <div className="app">{booting && splash}<TitleBar /></div>;

  const live = hostReq !== null;

  const createRoomOnly = async (policy: Policy, password: string) => {
    try {
      await api.createRoom(policy, password);
      setCreateRoomOpen(false);
      sfx.roomJoin();
      setInRoom(true);
      setView({ kind: 'room', animKey: Date.now() });
    } catch (e) {
      notify(String(e), true);
    }
  };

  const joinRoomByCode = async (code: string, password?: string) => {
    setPasswordPrompt(null);
    setView({ kind: 'joining', label: 'Conectando à sala P2P…' });
    try {
      await api.joinRoom(code, password);
      sfx.roomJoin();
      setInRoom(true);
      setView({ kind: 'room', directFallbackCode: null, animKey: Date.now() });
    } catch (e) {
      const msg = String(e);
      if (/SENHA_NECESSARIA|SENHA_INCORRETA/.test(msg)) {
        setView({ kind: 'hub' });
        setPasswordPrompt({ code, wrong: /SENHA_INCORRETA/.test(msg) });
        return;
      }
      if (/alpn|incompativel/i.test(msg)) {
        sfx.roomJoin();
        setInRoom(true);
        setView({ kind: 'room', directFallbackCode: code, animKey: Date.now() });
        return;
      }
      setView({ kind: 'hub' });
      notify(msg, true);
    }
  };

  const startOrUpdateStream = async (req: HostReq, mode: 'new' | 'edit') => {
    if (mode === 'new') {
      const wasInRoom = inRoom;
      await api.startHost(req);
      sfx.streamStart();
      setHostReq(req);
      setStartedAt(Date.now());
      setInRoom(true);
      setEditor(null);
      setView((v) => (wasInRoom && v.kind === 'room' ? v : { kind: 'room', animKey: wasInRoom ? 0 : Date.now() }));
    } else {
      await api.updateHost(req);
      setHostReq(req);
      setEditor(null);
      notify('Pronto. A transmissão continuou no ar.');
    }
  };

  const addContact = async (code: string, nick: string) => {
    try {
      await api.addContact(code, nick);
      refreshContacts();
      refreshRequests();
      notify('Pedido de amizade enviado. Quando a pessoa aceitar no ArcaCast dela, vocês aparecem online um para o outro.');
    } catch (e) { notify(String(e), true); }
  };

  const unread = Object.entries(chats).filter(([, c]) => c.unread > 0);
  const unreadCount = unread.reduce((n, [, c]) => n + c.unread, 0);
  // Abre na mensagem nova mais recente; sem nenhuma, na última conversa.
  const toggleChats = () => {
    if (chatOpen) return setChatOpen(false);
    const newest = [...(unread.length ? unread : Object.entries(chats))]
      .sort(([, a], [, b]) => (b.messages.at(-1)?.at ?? 0) - (a.messages.at(-1)?.at ?? 0))[0]?.[0];
    const id = unread.length ? newest : chatWith ?? newest;
    if (id) openChat(id); else setChatOpen(true);
  };
  const joinFromChat = (code: string) => {
    if (inRoom) return setLeavingFor(code);
    setChatOpen(false);
    void joinRoomByCode(code);
  };

  const stopMyStream = async () => {
    await api.stopHost();
    sfx.streamStop();
    setHostReq(null);
    notify('Sua tela foi encerrada. Você continua na sala.');
  };

  const leaveRoom = async () => {
    await api.leaveRoom();
    sfx.roomLeave();
    setHostReq(null);
    setInRoom(false);
    setView({ kind: 'hub' });
  };

  return (
    <div className="app">
      {booting && splash}

      <TitleBar
        onSettings={() => setSettings(true)}
        chats={{ open: chatOpen, unread: unreadCount, toggle: toggleChats }}
        onMockClose={() => setClosePrompt(true)}
        status={(
          <>
            {update && !updateOpen && (
              <button className="chip update-chip" title="Instalar a versão nova" onClick={() => setUpdateOpen('manual')}>
                ATUALIZAÇÃO {update.version}
              </button>
            )}
            {inRoom && view.kind !== 'room' && (
              <button className="live-badge" style={{ border: 0, cursor: 'pointer' }} onClick={() => setView({ kind: 'room', animKey: 0 })}>
                {live ? 'AO VIVO · VOLTAR À SALA' : 'NA SALA · VOLTAR'}
              </button>
            )}
          </>
        )}
      />

      <div className="main">
        {xmas && view.kind === 'hub' && <Snow />}
        {xmas && view.kind === 'hub' && !booting && <SleighFlyby />}
        {view.kind === 'hub' && (
          <Hub
            info={info}
            booted={hubReady}
            contacts={contacts}
            requests={requests}
            onRespondRequest={(r, accept) => void respondRequest(r, accept)}
            inRoom={inRoom}
            live={live}
            notify={notify}
            onProfile={async (nick, color) => {
              try { await api.setProfile(nick, color); setInfo(await api.appInfo()); } catch (e) { notify(String(e), true); }
            }}
            onStartStream={() => setView({ kind: 'setup' })}
            onCreateRoom={() => setCreateRoomOpen(true)}
            version={info.version}
            notesUnseen={!notesSeen}
            onShowNotes={openNotes}
            onReturnRoom={() => setView({ kind: 'room', animKey: 0 })}
            onJoinRoom={(code) => void joinRoomByCode(code)}
            onAddContact={addContact}
            onRemoveContact={setRemoving}
            availability={prefs.availability}
            onAvailability={changeAvailability}
            chats={chats}
            onOpenChat={openChat}
          />
        )}

        {view.kind === 'joining' && (
          <div className="joining-screen">
            <div className="signal-pulse">
              <span className="ring r1" />
              <span className="ring r2" />
              <div className="core"><Broadcast /></div>
            </div>
            <div style={{ fontWeight: 600, color: 'var(--text)', fontSize: 14 }}>{view.label}</div>
            <div className="faint small">Estabelecendo túnel direto criptografado (QUIC P2P)…</div>
            <button className="btn sm" onClick={() => { void api.leaveRoom(); setInRoom(false); setView({ kind: 'hub' }); }}>
              Cancelar
            </button>
          </div>
        )}

        {view.kind === 'setup' && (
          <div className="view-fade" style={{ flex: 1, display: 'flex', minWidth: 0, minHeight: 0 }}>
            <Setup
              mode="new"
              inExistingRoom={inRoom}
              onCancel={() => setView({ kind: 'hub' })}
              onSubmit={(req) => startOrUpdateStream(req, 'new')}
            />
          </div>
        )}

        {view.kind === 'room' && (
          <Room
            key={view.animKey || 'active-room'}
            info={info}
            directFallbackCode={view.directFallbackCode}
            hostReq={hostReq}
            startedAt={startedAt}
            windowVisible={windowVisible}
            onHostReqChange={setHostReq}
            onOpenSetup={(mode, commonCodecs) => setEditor({ mode, commonCodecs })}
            covered={editor !== null}
            contacts={contacts}
            onAddContact={(code, nick) => void addContact(code, nick)}
            onOpenChat={openChat}
            onStopMyStream={stopMyStream}
            onLeaveRoom={leaveRoom}
            notify={notify}
          />
        )}

        {editor && view.kind === 'room' && (
          <div className="setup-layer view-fade">
            <Setup
              mode={editor.mode}
              initial={editor.mode === 'edit' ? hostReq : null}
              commonCodecs={editor.commonCodecs}
              inExistingRoom
              onCancel={() => setEditor(null)}
              onSubmit={(req) => startOrUpdateStream(req, editor.mode)}
            />
          </div>
        )}
      </div>

      {chatOpen && (
        <ChatDock
          contacts={contacts}
          chats={chats}
          selected={chatWith}
          myAvailability={prefs.availability}
          roomCode={roomCode}
          onSelect={openChat}
          onSend={async (id, text) => { await api.sendChat(id, text); refreshChats(); }}
          onInvite={async (c) => {
            const room = await api.roomStatus();
            if (!room) return;
            if (room.members.some((m) => m.id === c.id)) return notify(`${c.nick} já está nesta sala.`);
            await api.sendChat(c.id, inviteText(room.roomCode));
            refreshChats();
          }}
          onJoin={joinFromChat}
          onClear={(id) => void api.clearChat(id).then(refreshChats)}
          onClose={() => setChatOpen(false)}
        />
      )}

      {leavingFor && (
        <ConfirmModal
          title="Trocar de sala?"
          confirm="Trocar de sala"
          onCancel={() => setLeavingFor(null)}
          onConfirm={() => {
            const code = leavingFor;
            setLeavingFor(null);
            setChatOpen(false);
            setHostReq(null);
            setEditor(null);
            setInRoom(false);
            void joinRoomByCode(code);
          }}
        >
          <div className="dim small" style={{ lineHeight: 1.55 }}>
            Você sai da sala atual para entrar na outra.{live ? ' Sua transmissão é encerrada.' : ''}
          </div>
        </ConfirmModal>
      )}

      {removing && (
        <ConfirmModal
          title={`Remover ${removing.nick} dos contatos?`}
          confirm={<><Trash /> Remover</>}
          onCancel={() => setRemoving(null)}
          onConfirm={() => {
            const c = removing;
            setRemoving(null);
            if (chatWith === c.id) setChatWith(null);
            void api.removeContact(c.id)
              .then(() => { refreshContacts(); refreshChats(); notify(`${c.nick} saiu dos seus contatos.`); })
              .catch((e) => notify(String(e), true));
          }}
        >
          <div className="dim small" style={{ lineHeight: 1.55 }}>
            Vocês deixam de se ver online e de trocar mensagens, e a conversa é apagada. Para voltar atrás, você precisa
            adicionar {removing.nick} de novo pelo código.
          </div>
        </ConfirmModal>
      )}

      {settings && (
        <Settings
          info={info}
          prefs={prefs}
          onPrefs={setPrefs}
          onAvailability={changeAvailability}
          onShowNotes={() => { setSettings(false); openNotes(); }}
          autoUpdate={autoUpdate}
          onAutoUpdate={(v) => { setAutoUpdate(v); void api.setAutoUpdate(v); }}
          onCheckUpdate={checkUpdateNow}
          onClose={() => setSettings(false)}
        />
      )}
      {createRoomOpen && <CreateRoomModal onCancel={() => setCreateRoomOpen(false)} onCreate={createRoomOnly} />}
      {passwordPrompt && (
        <JoinPasswordModal
          wrong={passwordPrompt.wrong}
          onCancel={() => setPasswordPrompt(null)}
          onSubmit={(pw) => void joinRoomByCode(passwordPrompt.code, pw)}
        />
      )}
      {notesOpen && <NotesModal onClose={() => setNotesOpen(false)} />}
      {update && updateOpen && (
        <UpdateModal
          info={update}
          auto={updateOpen === 'auto'}
          onLater={() => { setUpdatePostponed(true); setUpdateOpen(null); }}
        />
      )}
      {closePrompt && <CloseModal inRoom={inRoom} live={live} onCancel={() => setClosePrompt(false)} />}

      <div className={`toast-stack ${chatOpen ? 'up' : ''}`}>
        {/* No Hub os pedidos ficam na lista de contatos; nas outras telas aparecem aqui embaixo. */}
        {requests.length > 0 && view.kind !== 'hub' && (
          <div className="toast">
            <div className="row">
              <span className="grow"><b>{requests[0].nick}</b> quer ser seu contato no ArcaCast.</span>
              <button className="btn sm ghost" onClick={() => void respondRequest(requests[0], false)}>Recusar</button>
              <button className="btn sm primary" onClick={() => void respondRequest(requests[0], true)}>Aceitar</button>
            </div>
          </div>
        )}
        {toasts.map((t) => (
          <div key={t.id} className={`toast ${t.error ? 'error' : ''}`}>
            <div className="row">
              <span className="grow">{t.msg}</span>
              {t.action && (
                <button className="btn sm light" onClick={() => { t.action!.run(); setToasts((l) => l.filter((x) => x.id !== t.id)); }}>{t.action.label}</button>
              )}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
