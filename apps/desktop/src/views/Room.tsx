import { useCallback, useEffect, useRef, useState } from 'react';
import { getCurrentWindow, LogicalSize, PhysicalPosition, PhysicalSize } from '@tauri-apps/api/window';
import { listen } from '@tauri-apps/api/event';
import { WebviewWindow } from '@tauri-apps/api/webviewWindow';
import {
  api, calcStreamParams, Channel, CONTENT_MODES, resIdForHeight, type AppInfo, type Contact, type ContentMode, type HostReq, type HostStatus,
  type Policy, type Quality, type ResId, type RoomStatus, type RoomStream, type StreamEvent, type StreamInfo, type ViewerStatus,
} from '../api';
import { VideoPlayer } from '../player';
import { Avatar, Meter, ResolutionPicker, fmtDuration } from '../components/bits';
import {
  Broadcast, Check, Copy, Eye, EyeOff, Fullscreen, Gauge, Grid, LogOut, Move, Mute, Pip, Play, PopOut, Sliders, StopScreen, Users, Volume, X,
} from '../icons';
import { dragWindow, pipLabel } from '../windowDrag';
import { PasswordField } from '../components/Modals';
import { AudioPicker } from '../components/AudioPicker';
import { PathHelp } from '../components/PathHelp';
import { qualityNoticeOn } from '../components/Settings';
import { Chat, Clock, Lock, Monitor, PencilOff, UserPlus } from '../icons';
import { sfx } from '../sfx';
import { isTauri } from '../mock';
import { RoomChat } from '../components/RoomChat';
import { onRoomEvent } from '../roomEvents';
import type { RoomChatMsg } from '../api';
import { MarkLayer, MarkTools, marksBlocked, useMarksShown, useMe, useRoomExtras, type MarkTool } from '../components/MarkLayer';

const IDLE_MS = 2600;
const QUALITY_LABEL: Record<Quality, string> = { original: 'ORIGINAL', medium: '720p', economy: '480p' };
const QUALITY_OPTIONS: { q: Quality; title: string; desc: string }[] = [
  { q: 'original', title: 'Original', desc: 'Qualidade nativa de quem transmite' },
  { q: 'medium', title: 'Intermediária · 720p', desc: '~2 a 4,5 Mbps · Muda na hora sem reconectar' },
  { q: 'economy', title: 'Econômica · 480p', desc: '~1,2 Mbps · Muda na hora sem reconectar' },
];
const win = () => getCurrentWindow();
const RETRYABLE = /repassador|replaced|timed out|reset|timeout/i;
/** Os dois PCs não conseguiram se ligar direto (não é falta de velocidade). */
const NO_PATH = /sem caminho/i;
const NO_PATH_RETRY_MS = 12000;
const NOTICE_MS = 6000;

function friendlyReason(reason: string): string {
  const r = reason.toLowerCase();
  if (r.includes('removido')) return 'Você foi removido da sala.';
  if (r.includes('recusou')) return 'A sua entrada foi recusada.';
  if (r.includes('nao esta transmitindo') || r.includes('nao esta aberta')) return 'Transmissão encerrada.';
  if (NO_PATH.test(r)) return 'Ainda não deu para ligar o seu PC direto no dele.';
  if (r.includes('versao') || r.includes('alpn')) return 'Versões diferentes do ArcaCast. Atualizem os aplicativos.';
  if (r.includes('encerrada') || r === 'bye' || r === '') return 'A transmissão terminou.';
  return reason.charAt(0).toUpperCase() + reason.slice(1);
}

// -----------------------------------------------------------------------------
// Bloco de vídeo para assistir a transmissão de um amigo na sala

export function RemoteStreamTile({
  stream,
  focused,
  canFocus,
  onFocus,
  onPopOut,
  inPip,
  onClosePip,
}: {
  stream: RoomStream;
  focused: boolean;
  canFocus: boolean;
  onFocus: () => void;
  /** Abre esta transmissão numa janela separada (para levar a outro monitor). */
  onPopOut?: () => void;
  /** Renderizado dentro da janela PiP própria desta transmissão. */
  inPip?: boolean;
  onClosePip?: () => void;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const playerRef = useRef<VideoPlayer | null>(null);
  const [watching, setWatching] = useState(true);
  const [phase, setPhase] = useState<'connecting' | 'pending' | 'playing' | 'ended'>('connecting');
  const [info, setInfo] = useState<StreamInfo | null>(null);
  const [status, setStatus] = useState<ViewerStatus | null>(null);
  const [errText, setErrText] = useState('');
  const [volume, setVolume] = useState(1);
  const [muted, setMuted] = useState(false);
  const [quality, setQuality] = useState<Quality>(() => (localStorage.getItem('arca.quality') as Quality) || 'original');
  const [qualityMenu, setQualityMenu] = useState(false);
  const [reconnectTick, setReconnectTick] = useState(0);
  const [noPath, setNoPath] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const retries = useRef(0);
  const code = stream.streamerCode;
  const me = useMe();
  const extras = useRoomExtras();
  const marksOn = useMarksShown();
  const [tool, setTool] = useState<MarkTool>(null);
  const marksWhy = marksBlocked(extras, stream.streamerId, stream.streamerName);

  useEffect(() => {
    if (!watching) {
      api.stopWatch(code);
      return;
    }
    let active = true;
    let retry = 0;
    const finish = (reason: string) => {
      const path = NO_PATH.test(reason);
      setNoPath(path);
      setPhase('ended');
      setErrText(friendlyReason(reason));
      // O caminho pode abrir a qualquer momento (ou alguém entrar e servir de ponte): continua tentando.
      if (path) retry = window.setTimeout(() => active && setReconnectTick((n) => n + 1), NO_PATH_RETRY_MS);
    };
    const player = new VideoPlayer(canvasRef.current!);
    player.onNeedKeyframe = () => api.requestKeyframe(code);
    playerRef.current = player;
    setPhase('connecting');

    const video = new Channel<ArrayBuffer>();
    video.onmessage = (buf) => {
      if (!active) return;
      player.push(buf);
      setPhase((p) => (p === 'playing' ? p : 'playing'));
    };
    const events = new Channel<StreamEvent>();
    events.onmessage = (ev) => {
      if (!active) return;
      if (ev.type === 'info') {
        setInfo(ev);
        if (ev.video) void player.configure(ev.video);
      } else if (ev.type === 'pending') {
        setPhase('pending');
      } else if (ev.type === 'ended') {
        if (RETRYABLE.test(ev.reason) && !NO_PATH.test(ev.reason) && retries.current < 5) {
          retries.current++;
          setPhase('connecting');
          window.setTimeout(() => active && setReconnectTick((n) => n + 1), 700);
        } else {
          finish(ev.reason);
        }
      }
    };

    api.watch(code, quality, video, events)
      .then(() => { retries.current = 0; api.setVolume(muted ? 0 : volume, code); })
      .catch((e) => { if (active) finish(String(e)); });

    const t = setInterval(() => {
      if (!document.hidden) api.viewerStatus(code).then((s) => active && setStatus(s)).catch(() => {});
    }, 1000);

    return () => {
      active = false;
      clearInterval(t);
      clearTimeout(retry);
      api.stopWatch(code);
      player.close();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [code, watching, reconnectTick]);

  useEffect(() => {
    if (watching) api.setVolume(muted ? 0 : volume, code);
  }, [volume, muted, code, watching]);

  const changeQuality = async (q: Quality) => {
    setQualityMenu(false);
    // Só ignora se já é a preferida E a recebida (o host pode ter rebaixado ou servido outra camada).
    if (q === quality && q === shownQuality) return;
    try { localStorage.setItem('arca.quality', q); } catch { /* ignore */ }
    setQuality(q);
    const switchedLive = await api.setWatchQuality(code, q).catch(() => false);
    if (!switchedLive) {
      setReconnectTick((n) => n + 1);
    }
  };

  const v = info?.video;
  const hw = playerRef.current?.stats.hardware;
  // Qualidade realmente recebida: o ABR pode ter rebaixado, e o host avisa quando serve outra camada
  // (720p sem a camada 720p vira a original). A escolhida fica guardada em `quality` e vale para a próxima conexão.
  const shownQuality: Quality = watching && status ? status.quality : quality;
  const autoDown = !!(watching && status?.autoLayer && shownQuality !== 'original');
  // Aviso curto só quando a qualidade desce; o selo do menu de qualidade continua mostrando "AUTO".
  const lastNotice = useRef<{ q: Quality; at: number } | null>(null);
  useEffect(() => {
    if (!autoDown || !qualityNoticeOn()) return;
    const last = lastNotice.current;
    // Rede que fica subindo e descendo não repete o mesmo aviso o tempo todo.
    if (last && last.q === shownQuality && Date.now() - last.at < 5 * 60_000) return;
    lastNotice.current = { q: shownQuality, at: Date.now() };
    setNotice(`Sua internet oscilou: ${QUALITY_LABEL[shownQuality]} por enquanto, para a imagem não travar`);
    const t = window.setTimeout(() => setNotice(null), NOTICE_MS);
    return () => { clearTimeout(t); setNotice(null); };
  }, [autoDown, shownQuality]);
  const waitingPath = watching && !!status?.relayBlocked;
  // Original de 720p ou menos: não existe camada 720p, então a opção não faz sentido.
  const hide720 = shownQuality === 'original' && !!v && v.height <= 720;
  const qualityOptions = QUALITY_OPTIONS.filter((o) => !(hide720 && o.q === 'medium'));

  return (
    <div className={`stream-tile ${focused ? 'focused' : ''}`} onDoubleClick={canFocus ? onFocus : undefined}>
      <canvas ref={canvasRef} style={{ display: watching ? 'block' : 'none' }} />
      {me && marksOn && watching && phase === 'playing' && !waitingPath && (
        <MarkLayer streamId={stream.streamerId} videoRef={canvasRef} tool={tool} onToolDone={() => setTool(null)} me={me}
          enabled={!marksWhy} />
      )}

      {inPip && (
        <div className="pip-bar chrome">
          <Move width={13} className="dim" />
          <span className="ellipsis grow">Arraste para mover · {stream.streamerName}</span>
          <button className="icon-btn sm" title="Devolver para a janela da sala" onClick={onClosePip}><X /></button>
        </div>
      )}

      {!watching && (
        <div className="overlay-msg">
          <div className="box">
            <Avatar nick={stream.streamerName} color={stream.streamerColor} size={42} />
            <div style={{ color: 'var(--text)', fontWeight: 600 }}>{stream.streamerName} está transmitindo</div>
            <div className="dim small">{stream.title}</div>
            <button className="btn primary" onClick={() => setWatching(true)}><Play /> Assistir tela</button>
          </div>
        </div>
      )}

      {watching && phase !== 'playing' && !(waitingPath && phase !== 'ended') && (
        <div className="overlay-msg">
          <div className="box">
            {phase === 'connecting' && <><div className="spinner" /><div>Conectando a {stream.streamerName}…</div></>}
            {phase === 'pending' && <><div className="spinner" /><div>Aguardando aceitação…</div></>}
            {phase === 'ended' && (
              <>
                <div style={{ color: 'var(--text)', fontWeight: noPath ? 600 : 400 }}>{errText}</div>
                {noPath && <div className="dim small">O ArcaCast tenta de novo sozinho em alguns segundos.</div>}
                <button className="btn sm" onClick={() => setReconnectTick((n) => n + 1)}>{noPath ? 'Tentar agora' : 'Tentar novamente'}</button>
                {noPath && <PathHelp name={stream.streamerName} />}
              </>
            )}
          </div>
        </div>
      )}

      {waitingPath && phase !== 'ended' && (
        <div className="overlay-msg path-wait">
          <div className="box">
            <div className="spinner" />
            <div style={{ color: 'var(--text)', fontWeight: 600 }}>Abrindo caminho direto até {stream.streamerName}…</div>
            <div className="dim small">A imagem aparece assim que os dois PCs conseguirem se ligar. Você não precisa fazer nada.</div>
            <PathHelp name={stream.streamerName} />
          </div>
        </div>
      )}

      {watching && phase === 'playing' && !waitingPath && (status?.reconnecting || notice) && (
        <div className="tile-notice" role="status">
          {status?.reconnecting ? 'Trocando de caminho, a imagem já volta…' : notice}
        </div>
      )}

      <div className={`tile-head chrome ${inPip ? 'below-bar' : ''}`}>
        <Avatar nick={stream.streamerName} color={stream.streamerColor} size={22} />
        <span className="tile-author">{stream.streamerName}</span>
        <span className="ellipsis dim small grow">{info?.title || stream.title}</span>
        {watching && phase === 'playing' && (
          <div className="hud">
            <span className={status?.direct ? 'p2p' : ''}>
              {status ? `${status.direct ? 'P2P' : 'PONTE'}${status.viaRelay ? ' ↳REDE' : ''}` : '…'}
            </span>
            <span className="sep">•</span><span title={status?.smoothMs ? `Folga de ${Math.round(status.smoothMs)} ms para a imagem sair lisa` : undefined}>{status ? `${status.rttMs.toFixed(0)} ms` : '—'}</span>
            <span className="sep">•</span><span>{v ? `${v.height}p${status ? Math.round(status.fps) : v.fps}` : '—'}</span>
            <span className="sep">•</span><span>{status ? `${(status.kbps / 1000).toFixed(1)} Mbps` : '—'}</span>
            <span className="sep">•</span><span>{v ? `${v.codec.toUpperCase()}${hw ? ' HW' : ''}` : '—'}</span>
            {status && status.relayingTo > 0 && <><span className="sep">•</span><span title="Repassando pacotes para amigos">↪ {status.relayingTo}</span></>}
          </div>
        )}
      </div>

      {watching && (
        <div className="tile-controls chrome">
          <button className="icon-btn sm" title="Silenciar" onClick={() => setMuted((m) => !m)}>
            {muted || volume === 0 ? <Mute /> : <Volume />}
          </button>
          <input className="vol" type="range" min={0} max={150} value={Math.round(volume * 100)}
            onChange={(e) => { setVolume(Number(e.target.value) / 100); setMuted(false); }} />
          <div style={{ position: 'relative' }}>
            <button className="q-btn" title="Qualidade recebida (troca na hora)" onClick={() => setQualityMenu((o) => !o)}>
              <Gauge width={14} /> {QUALITY_LABEL[shownQuality]}{autoDown ? ' · AUTO' : ''}
            </button>
            {qualityMenu && (
              <div className="menu" style={{ left: 0, bottom: 36 }}>
                {qualityOptions.map(({ q, title, desc }) => (
                  <button key={q} onClick={() => void changeQuality(q)}>
                    <div className={`radio ${shownQuality === q ? 'on' : ''}`} />
                    <div><div>{title}</div><div className="d">{desc}</div></div>
                  </button>
                ))}
              </div>
            )}
          </div>
          {me && marksOn && phase === 'playing' && <MarkTools tool={tool} setTool={setTool} blocked={marksWhy} />}
          {canFocus && (
            <button className="btn sm ghost" onClick={onFocus}>
              {focused ? 'Ver lado a lado' : 'Focar tela'}
            </button>
          )}
          {onPopOut && (
            <button className="icon-btn sm" title="Abrir em janela separada (arraste para outro monitor)" onClick={onPopOut}>
              <PopOut />
            </button>
          )}
          <button className="icon-btn sm" title="Pausar recepção desta tela (economiza internet)" onClick={() => setWatching(false)}>
            <EyeOff />
          </button>
        </div>
      )}
    </div>
  );
}

// -----------------------------------------------------------------------------
// Prévia local instantânea em 60 FPS (sem reiniciar decoder ao atualizar estatísticas!)

function LocalPreviewTile({
  info,
  hostStatus,
  showTechHud,
  windowVisible,
  focused,
  canFocus,
  onFocus,
  onEdit,
}: {
  info: AppInfo;
  hostStatus: HostStatus | null;
  showTechHud: boolean;
  windowVisible: boolean;
  focused: boolean;
  canFocus: boolean;
  onFocus: () => void;
  onEdit: () => void;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [previewOn, setPreviewOn] = useState(true);
  const [ready, setReady] = useState(false);
  const extras = useRoomExtras();
  const marksOn = useMarksShown();
  const [tool, setTool] = useState<MarkTool>(null);
  const me = { id: info.id, name: info.profile.nick, color: info.profile.color };
  const marksAllowed = extras?.myMarksAllowed ?? true;
  const marksWhy = extras && !extras.available ? 'Quem criou a sala usa uma versão do ArcaCast sem desenhos' : !marksAllowed ? 'Desenhos desligados na sua tela' : null;

  const activePreview = previewOn && windowVisible;
  // Reassina a prévia se ela parar de chegar enquanto o encoder está produzindo quadros.
  const [resub, setResub] = useState(0);
  const lastFrameAt = useRef(0);
  const encodingRef = useRef(false);
  encodingRef.current = (hostStatus?.fps ?? 0) > 0;

  useEffect(() => {
    if (!activePreview || !canvasRef.current) {
      api.stopHostPreview();
      setReady(false);
      return;
    }
    let alive = true;
    const token = Date.now() * 1000 + Math.floor(Math.random() * 1000);
    lastFrameAt.current = performance.now();
    const player = new VideoPlayer(canvasRef.current);
    player.onNeedKeyframe = () => {
      void api.requestPreviewKeyframe();
    };
    const video = new Channel<ArrayBuffer>();
    video.onmessage = (buf) => {
      if (!alive) return;
      lastFrameAt.current = performance.now();
      player.push(buf);
      setReady((r) => (r ? r : true));
    };
    const watchdog = window.setInterval(() => {
      if (alive && encodingRef.current && performance.now() - lastFrameAt.current > 2000) {
        setResub((n) => n + 1);
      }
    }, 1000);
    const events = new Channel<StreamEvent>();
    events.onmessage = (ev) => {
      if (!alive) return;
      if (ev.type === 'info' && ev.video) {
        void player.configure(ev.video);
      }
    };
    void api.subscribeHostPreview(video, events, token);
    return () => {
      alive = false;
      clearInterval(watchdog);
      api.stopHostPreview(token);
      player.close();
    };
  }, [activePreview, resub]);

  const problem = hostStatus?.error ?? (hostStatus?.sourcePaused
    ? 'A janela transmitida está minimizada ou parada (espectadores veem o último quadro).'
    : null);

  return (
    <div className={`stream-tile my-tile ${focused ? 'focused' : ''}`} onDoubleClick={canFocus ? onFocus : undefined}>
      <canvas ref={canvasRef} style={{ display: activePreview ? 'block' : 'none' }} />
      {marksOn && activePreview && ready && (
        <MarkLayer streamId={info.id} videoRef={canvasRef} tool={tool} onToolDone={() => setTool(null)} me={me} enabled={!marksWhy} />
      )}

      {!previewOn && (
        <div className="overlay-msg">
          <div className="box">
            <EyeOff width={28} />
            <div style={{ color: 'var(--text)', fontWeight: 600 }}>Prévia oculta (economia de GPU)</div>
            <div className="dim small">Sua transmissão continua saindo normalmente para a sala.</div>
            <button className="btn sm" onClick={() => setPreviewOn(true)}><Eye /> Mostrar retorno ao vivo</button>
          </div>
        </div>
      )}

      {activePreview && !ready && (
        <div className="overlay-msg"><div className="spinner" /></div>
      )}

      <div className="tile-head chrome">
        <span className="live-badge">SUA TELA</span>
        <span className="ellipsis dim small grow">{hostStatus?.title ?? info.profile.nick}</span>
        {hostStatus && (
          <span className="chip" title="Sua tela está sendo transmitida para a sala mesmo sem ninguém assistindo">
            {hostStatus.members.length === 0
              ? 'AO VIVO · NINGUÉM ASSISTINDO AINDA'
              : `AO VIVO · ${hostStatus.members.length} ASSISTINDO`}
          </span>
        )}
        {showTechHud && hostStatus && (
          <div className="hud">
            <span>{`${hostStatus.height}p${Math.round(hostStatus.fps)}`}</span>
            <span className="sep">•</span>
            <span>{`${(hostStatus.kbps / 1000).toFixed(1)} Mbps`}</span>
            {hostStatus.abrActive && <><span className="sep">•</span><span className="p2p">ABR</span></>}
            {hostStatus.mediumActive && <><span className="sep">•</span><span>+720p</span></>}
            {hostStatus.economyActive && <><span className="sep">•</span><span>+480p</span></>}
          </div>
        )}
      </div>

      {problem && (
        <div className="tile-banner">
          <span style={{ color: 'var(--accent)' }}>●</span>
          <span className="grow">{problem}</span>
          {hostStatus?.errorKind === 'camera_privacy' && (
            <button className="btn sm" onClick={() => void api.openCameraPrivacy()}>Abrir configurações da câmera</button>
          )}
          {hostStatus?.error && (
            <button className="btn sm" onClick={onEdit}>Escolher outra tela</button>
          )}
        </div>
      )}

      <div className="tile-controls chrome">
        <button className="btn sm ghost" onClick={() => setPreviewOn((p) => !p)} title="Pausar/mostrar retorno visual local">
          {previewOn ? <><EyeOff /> Ocultar prévia</> : <><Eye /> Mostrar prévia</>}
        </button>
        <button className="btn sm ghost" onClick={onEdit}><Sliders /> Trocar tela ou áudio</button>
        {marksOn && activePreview && ready && <MarkTools tool={tool} setTool={setTool} blocked={marksWhy} />}
        {extras?.available && (
          <button className={`icon-btn sm mark-tool ${marksAllowed ? '' : 'on'}`} onClick={() => void api.setMarksAllowed(!marksAllowed)}
            title={marksAllowed ? 'Quem assiste pode desenhar e pingar na sua tela (some em poucos segundos). Clique para não deixar.' : 'Ninguém pode desenhar na sua tela. Clique para deixar de novo.'}>
            <PencilOff />
          </button>
        )}
        {canFocus && (
          <button className="btn sm ghost" onClick={onFocus}>
            {focused ? 'Ver lado a lado' : 'Focar tela'}
          </button>
        )}
      </div>
    </div>
  );
}

// -----------------------------------------------------------------------------
// Sala Unificada

interface RoomProps {
  info: AppInfo;
  directFallbackCode?: string | null;
  hostReq: HostReq | null;
  startedAt: number;
  windowVisible: boolean;
  onHostReqChange: (r: HostReq) => void;
  onOpenSetup: (mode: 'new' | 'edit', commonCodecs?: ('h264' | 'hevc' | 'av1')[]) => void;
  /** A escolha de tela está aberta por cima: os atalhos de teclado da sala ficam quietos. */
  covered: boolean;
  contacts: Contact[];
  onAddContact: (code: string, nick: string) => void;
  onOpenChat: (id: string) => void;
  onStopMyStream: () => Promise<void>;
  onLeaveRoom: () => Promise<void>;
  notify: (msg: string, error?: boolean) => void;
}

export function Room({
  info, directFallbackCode, hostReq, startedAt, windowVisible, onHostReqChange, onOpenSetup, covered, contacts, onAddContact, onOpenChat,
  onStopMyStream, onLeaveRoom, notify,
}: RoomProps) {
  const [room, setRoom] = useState<RoomStatus | null>(null);
  const [hostStatus, setHostStatus] = useState<HostStatus | null>(null);
  const [now, setNow] = useState(Date.now());
  const [showSidebar, setShowSidebar] = useState(true);
  const [focusedId, setFocusedId] = useState<string | null>(null);
  const [fullscreen, setFullscreen] = useState(false);
  const [pip, setPip] = useState(false);
  const [hideUi, setHideUi] = useState(false);
  const [showAdvancedHost, setShowAdvancedHost] = useState(() => localStorage.getItem('arca.host.adv') === '1');
  const [gains, setGains] = useState<Record<string, number>>({});
  const savedBounds = useRef<{ size: PhysicalSize; pos: PhysicalPosition } | null>(null);
  const bitrateTimer = useRef(0);
  const [newPassword, setNewPassword] = useState('');
  /** Transmissões abertas em janela separada (streamerId -> código), para levar a outro monitor. */
  const [popped, setPopped] = useState<Record<string, string>>({});
  const [sideTab, setSideTab] = useState<'people' | 'chat'>('people');
  const [chat, setChat] = useState<RoomChatMsg[]>([]);
  const [unread, setUnread] = useState(0);
  const extras = useRoomExtras();
  const marksOn = useMarksShown();

  const hosting = hostReq !== null;
  const chatVisible = showSidebar && sideTab === 'chat' && !fullscreen && !pip && windowVisible;
  const chatVisibleRef = useRef(chatVisible);
  chatVisibleRef.current = chatVisible;
  const marksOnRef = useRef(marksOn);
  marksOnRef.current = marksOn;

  // Chat da sala: começa com o que já foi dito (até 50 mensagens) e acrescenta as novas.
  useEffect(() => {
    let lastSound = 0;
    const un = onRoomEvent('room-chat', (m) => {
      setChat((c) => [...c.slice(-199), m]);
      if (m.mine || chatVisibleRef.current) return;
      setUnread((n) => n + 1);
      if (Date.now() - lastSound > 1500) { lastSound = Date.now(); sfx.message(); }
    });
    api.roomExtras().then((x) => setChat(x.chat)).catch(() => {});
    return un;
  }, []);
  useEffect(() => { if (chatVisible) setUnread(0); }, [chatVisible]);

  // Ping de outra pessoa: um toque curto (no máximo um a cada 1,2 s).
  useEffect(() => {
    let last = 0;
    return onRoomEvent('room-mark', (e) => {
      if (e.mark.kind !== 'ping' || e.from === info.id || !marksOnRef.current) return;
      if (Date.now() - last > 1200) { last = Date.now(); sfx.ping(); }
    });
  }, [info.id]);

  const openSide = (tab: 'people' | 'chat') => {
    if (showSidebar && sideTab === tab) {
      setShowSidebar(false);
    } else {
      setSideTab(tab);
      setShowSidebar(true);
    }
  };

  useEffect(() => {
    if (hostReq) {
      setGains(Object.fromEntries(hostReq.audio.map((a) => [a.name, a.gain])));
    }
  }, [hostReq]);

  const toggleAdvancedHost = () => {
    setShowAdvancedHost((prev) => {
      const next = !prev;
      try { localStorage.setItem('arca.host.adv', next ? '1' : '0'); } catch { /* ignore */ }
      return next;
    });
  };

  const refreshAll = useCallback(() => {
    api.roomStatus().then((r) => r && setRoom(r)).catch(() => {});
    if (hosting) api.hostStatus().then(setHostStatus).catch(() => {});
    else setHostStatus(null);
    setNow(Date.now());
  }, [hosting]);

  useEffect(() => {
    refreshAll();
    const t = setInterval(() => { if (!document.hidden) refreshAll(); }, 1000);
    if (!isTauri) return () => clearInterval(t);
    const un = listen('room-updated', () => refreshAll());
    return () => { un.then((f) => f()); clearInterval(t); };
  }, [refreshAll]);

  useEffect(() => {
    if (!fullscreen && !pip) {
      setHideUi(false);
      return;
    }
    let timer = 0;
    const wake = () => {
      setHideUi(false);
      clearTimeout(timer);
      timer = window.setTimeout(() => setHideUi(true), IDLE_MS);
    };
    wake();
    window.addEventListener('mousemove', wake);
    window.addEventListener('keydown', wake);
    return () => { clearTimeout(timer); window.removeEventListener('mousemove', wake); window.removeEventListener('keydown', wake); };
  }, [fullscreen, pip]);

  const toggleFullscreen = useCallback(async () => {
    if (!isTauri) return setFullscreen((f) => !f);
    const next = !(await win().isFullscreen());
    await win().setFullscreen(next);
    setFullscreen(next);
  }, []);

  const togglePip = useCallback(async () => {
    if (!isTauri) return setPip((p) => !p);
    const w = win();
    if (!pip) {
      savedBounds.current = { size: await w.outerSize(), pos: await w.outerPosition() };
      await w.setAlwaysOnTop(true);
      await w.setSize(new LogicalSize(480, 270));
      setPip(true);
    } else {
      await w.setAlwaysOnTop(false);
      if (savedBounds.current) {
        await w.setSize(savedBounds.current.size);
        await w.setPosition(savedBounds.current.pos);
      }
      setPip(false);
    }
  }, [pip]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (covered || e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement || e.target instanceof HTMLTextAreaElement) return;
      if (e.key === 'f' || e.key === 'F11') {
        e.preventDefault();
        void toggleFullscreen();
      } else if (e.key === 'Escape' && fullscreen) {
        e.preventDefault();
        void toggleFullscreen();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [fullscreen, toggleFullscreen, covered]);

  const handleLeave = async () => {
    if (isTauri) {
      if (pip) await togglePip();
      if (await win().isFullscreen()) await win().setFullscreen(false);
    }
    await onLeaveRoom();
  };

  const remoteStreams: RoomStream[] = room
    ? room.streams.filter((s) => s.streamerId !== info.id)
    : directFallbackCode
      ? [{
          streamerId: 'direct',
          streamerCode: directFallbackCode,
          streamerName: 'Transmissão direta',
          streamerColor: '#FF5500',
          title: 'Transmissão P2P',
          codec: 'H264',
          width: 1920,
          height: 1080,
          fps: 60,
          hasAudio: true,
          viewers: 1,
        }]
      : [];

  const prevRemoteIds = useRef<string[] | null>(null);
  useEffect(() => {
    const cur = remoteStreams.map((s) => s.streamerId);
    if (prevRemoteIds.current !== null) {
      if (cur.some((id) => !prevRemoteIds.current!.includes(id))) sfx.streamStart();
      else if (prevRemoteIds.current.some((id) => !cur.includes(id))) sfx.streamStop();
    }
    prevRemoteIds.current = cur;
  }, [remoteStreams]);

  const totalStreams = remoteStreams.length + (hosting ? 1 : 0);
  const inlineRemote = remoteStreams.filter((s) => !(s.streamerId in popped));
  const poppedStreams = remoteStreams.filter((s) => s.streamerId in popped);
  const shownCount = inlineRemote.length + (hosting ? 1 : 0);

  const unpop = (id: string) => setPopped((p) => {
    const n = { ...p };
    delete n[id];
    return n;
  });

  const popOut = async (s: RoomStream) => {
    // Desmontar o bloco da sala encerra a recepção aqui; a janela nova reconecta em seguida.
    setPopped((p) => ({ ...p, [s.streamerId]: s.streamerCode }));
    if (!isTauri) return;
    await new Promise((r) => setTimeout(r, 120));
    const q = new URLSearchParams({
      code: s.streamerCode, id: s.streamerId, name: s.streamerName, color: s.streamerColor, title: s.title,
    });
    const w = new WebviewWindow(pipLabel(s.streamerCode), {
      url: `index.html#pip&${q.toString()}`,
      title: `${s.streamerName} · ArcaCast`,
      width: 640,
      height: 360,
      minWidth: 320,
      minHeight: 180,
      decorations: false,
      alwaysOnTop: true,
      backgroundColor: '#000000',
    });
    void w.once('tauri://error', (e) => {
      notify(`Não foi possível abrir a janela separada: ${String(e.payload)}`, true);
      unpop(s.streamerId);
    });
    void w.once('tauri://destroyed', async () => {
      // Para a recepção da janela fechada antes de o bloco da sala voltar a assistir.
      await api.stopWatch(s.streamerCode).catch(() => {});
      unpop(s.streamerId);
    });
  };

  const popIn = async (s: { streamerId: string; streamerCode: string }) => {
    const w = isTauri ? await WebviewWindow.getByLabel(pipLabel(s.streamerCode)) : null;
    if (w) await w.close();
    else unpop(s.streamerId);
  };

  // Transmissão que acabou fecha a janela separada dela.
  const liveCodes = remoteStreams.map((s) => s.streamerCode).join('|');
  useEffect(() => {
    const alive = new Set(liveCodes.split('|'));
    for (const [id, code] of Object.entries(popped)) {
      if (!alive.has(code)) void popIn({ streamerId: id, streamerCode: code });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [liveCodes]);
  // Sair da sala fecha todas as janelas separadas.
  const poppedRef = useRef(popped);
  poppedRef.current = popped;
  useEffect(() => () => {
    if (!isTauri) return;
    for (const code of Object.values(poppedRef.current)) {
      void WebviewWindow.getByLabel(pipLabel(code)).then((w) => w?.close());
    }
  }, []);
  const canStartMyStream = !hosting && totalStreams < (room?.maxStreams ?? 2);

  const validFocus = focusedId && (focusedId === 'me' ? hosting : inlineRemote.some((s) => s.streamerId === focusedId))
    ? focusedId
    : null;

  // Uma mudança de cada vez, na ordem dos cliques; se falhar, a tela volta a mostrar o que está valendo.
  const updates = useRef<Promise<void>>(Promise.resolve());
  const applyHostUpdate = (next: HostReq) => {
    const before = hostReq;
    onHostReqChange(next);
    updates.current = updates.current.then(() => api.updateHost(next)).then(refreshAll).catch((e) => {
      if (before) onHostReqChange(before);
      notify(String(e), true);
    });
    return updates.current;
  };

  const activeMode: ContentMode = hostReq?.contentMode ?? (hostReq?.fps === 30 ? 'reading' : 'games');
  const activeRes: ResId = hostReq ? resIdForHeight(hostReq.height) : '1080p';

  const pickContentMode = (m: ContentMode) => {
    if (!hostReq) return;
    const p = calcStreamParams(m, activeRes);
    void applyHostUpdate({ ...hostReq, contentMode: m, height: p.height, fps: p.fps, bitrateKbps: p.kbps });
  };

  const pickResolution = (r: ResId) => {
    if (!hostReq) return;
    const p = calcStreamParams(activeMode, r);
    void applyHostUpdate({ ...hostReq, contentMode: activeMode, height: p.height, fps: p.fps, bitrateKbps: p.kbps });
  };

  const setBitrate = (kbps: number) => {
    if (!hostReq) return;
    onHostReqChange({ ...hostReq, bitrateKbps: kbps });
    clearTimeout(bitrateTimer.current);
    bitrateTimer.current = window.setTimeout(() => api.setHostBitrate(kbps), 150);
  };

  const roomCode = room?.roomCode ?? directFallbackCode ?? info.code;
  const members = room?.members ?? [];
  const pending = room?.pending ?? hostStatus?.pending ?? [];
  const isOwner = room?.isOwner ?? hosting;

  return (
    <div className={`room-view room-enter ${fullscreen ? 'is-fullscreen' : ''} ${pip ? 'is-pip' : ''} ${hideUi ? 'hide-ui' : ''}`}>
      <div className="room-glow-sweep" aria-hidden="true" />

      {!pip && (
        <div className="page-head room-head chrome">
          {totalStreams > 0 ? <span className="live-badge">AO VIVO</span> : <span className="chip accent">SALA ABERTA</span>}
          {hosting && <span className="mono dim small">{fmtDuration(now - startedAt)}</span>}
          <h1 className="ellipsis" style={{ fontWeight: 600, fontSize: 14, marginLeft: 4 }}>
            {room ? `Sala de ${room.ownerName}` : 'Transmissão'}
          </h1>
          <span className="dim small ellipsis">· {members.length || 1} na sala{totalStreams > 0 ? ` · ${totalStreams}/2 telas` : ''}</span>
          {room?.hasPassword && <span className="chip" title="Só entra quem digitar a senha"><Lock width={11} /> COM SENHA</span>}

          <div className="spacer" />

          {shownCount > 1 && (
            <button className={`btn sm ${validFocus === null ? 'on-btn' : ''}`} title="Alternar grade 2 telas / foco"
              onClick={() => setFocusedId(validFocus ? null : (inlineRemote[0]?.streamerId ?? 'me'))}>
              <Grid /> {validFocus ? 'Ver 2 telas lado a lado' : '2 telas lado a lado'}
            </button>
          )}

          {!hosting ? (
            <button
              className="btn sm primary"
              disabled={!canStartMyStream}
              title={canStartMyStream ? 'Compartilhar sua janela ou monitor nesta sala' : 'Já há 2 pessoas transmitindo simultaneamente'}
              onClick={() => onOpenSetup('new', room?.commonCodecs)}
            >
              <Broadcast /> Transmitir tela
            </button>
          ) : (
            <>
            <button className="btn sm" title="Escolher outra janela, tela, câmera ou áudio sem parar a transmissão"
              onClick={() => onOpenSetup('edit', room?.commonCodecs)}>
              <Monitor /> Trocar tela
            </button>
            <button className="btn sm danger" title="Para apenas a sua tela (você continua na sala)" onClick={() => void onStopMyStream()}>
              <StopScreen /> Parar minha tela
            </button>
            </>
          )}

          <button className="btn sm" onClick={async () => {
            await navigator.clipboard.writeText(roomCode);
            notify('Código da sala copiado! Mande no Discord para seus amigos entrarem.');
          }}>
            <Copy /> Convidar
          </button>

          {totalStreams > 0 && (
            <>
              <button className="icon-btn sm" title="Janela flutuante (PiP)" onClick={() => void togglePip()}><Pip /></button>
              <button className="icon-btn sm" title="Tela cheia (F)" onClick={() => void toggleFullscreen()}><Fullscreen /></button>
            </>
          )}

          <button className={`icon-btn sm chat-btn ${showSidebar && sideTab === 'chat' ? 'on' : ''}`} title="Chat da sala" onClick={() => openSide('chat')}>
            <Chat />
            {unread > 0 && <span className="unread">{unread > 9 ? '9+' : unread}</span>}
          </button>
          <button className={`icon-btn sm ${showSidebar && sideTab === 'people' ? 'on' : ''}`} title="Participantes e ajustes" onClick={() => openSide('people')}>
            <Users />
          </button>

          <button className="btn sm ghost" title={isOwner ? 'Fechar sala' : 'Sair da sala'} onClick={() => void handleLeave()}>
            <LogOut /> {isOwner ? 'Fechar sala' : 'Sair'}
          </button>
        </div>
      )}

      <div className={`room-body ${!showSidebar || fullscreen || pip ? 'no-side' : ''}`}>
        <section className="room-stage-col" onMouseDown={pip ? dragWindow : undefined}>
          {totalStreams === 0 ? (
            <div className="stage-empty panel">
              <div className="lobby-avatars">
                {members.map((m) => (
                  <div key={m.id} className="lobby-member">
                    <Avatar nick={m.name} color={m.color} size={46} />
                    <span className="small ellipsis" style={{ maxWidth: 96 }}>{m.name}</span>
                  </div>
                ))}
              </div>
              <div style={{ fontSize: 16, fontWeight: 600 }}>Ninguém compartilhando tela agora</div>
              <div className="dim small" style={{ maxWidth: 420 }}>
                Qualquer participante desta sala pode puxar a transmissão a qualquer momento — até 2 telas ao mesmo tempo.
              </div>
              <div className="row" style={{ marginTop: 6 }}>
                <button className="btn primary lg" onClick={() => onOpenSetup('new', room?.commonCodecs)}>
                  <Broadcast /> Compartilhar minha tela
                </button>
                <button className="btn lg" onClick={async () => {
                  await navigator.clipboard.writeText(roomCode);
                  notify('Código da sala copiado!');
                }}>
                  <Copy /> Copiar código da sala
                </button>
              </div>
            </div>
          ) : (
            <>
            {poppedStreams.length > 0 && !pip && !fullscreen && (
              <div className="popped-bar">
                {poppedStreams.map((s) => (
                  <div key={s.streamerId} className="row popped-item">
                    <PopOut width={15} className="dim" />
                    <span className="ellipsis small grow"><b>{s.streamerName}</b> está numa janela separada</span>
                    <button className="btn sm light" onClick={() => void popIn(s)}>Trazer de volta</button>
                  </div>
                ))}
              </div>
            )}
            {shownCount === 0 ? (
              <div className="stage-empty panel">
                <PopOut width={28} className="dim" />
                <div style={{ fontSize: 15, fontWeight: 600 }}>As transmissões estão em janelas separadas</div>
                <div className="dim small">Arraste cada janela para o monitor que preferir. Feche a janela para a tela voltar para cá.</div>
              </div>
            ) : (
            <div className={`stage-grid count-${validFocus ? 1 : shownCount}`}>
              {inlineRemote
                .filter((s) => !validFocus || validFocus === s.streamerId)
                .map((s) => (
                  <RemoteStreamTile
                    key={s.streamerId}
                    stream={s}
                    focused={validFocus === s.streamerId}
                    canFocus={shownCount > 1}
                    onFocus={() => setFocusedId(validFocus === s.streamerId ? null : s.streamerId)}
                    onPopOut={pip ? undefined : () => void popOut(s)}
                  />
                ))}

              {hosting && (!validFocus || validFocus === 'me') && (
                <LocalPreviewTile
                  info={info}
                  hostStatus={hostStatus}
                  showTechHud={showAdvancedHost}
                  windowVisible={windowVisible}
                  focused={validFocus === 'me'}
                  canFocus={shownCount > 1}
                  onFocus={() => setFocusedId(validFocus === 'me' ? null : 'me')}
                  onEdit={() => onOpenSetup('edit', room?.commonCodecs)}
                />
              )}
            </div>
            )}
            </>
          )}

          {/* Painel de controle de quem transmite: Modo Simplificado por padrão + Checkbox de Opções Avançadas! */}
          {hosting && hostReq && !fullscreen && !pip && (
            <div className="host-deck panel">
              <div className="deck-head">
                <span className="deck-title">Sua transmissão</span>
                <div className="option adv-toggle" onClick={toggleAdvancedHost}>
                  <div className={`check ${showAdvancedHost ? 'on' : ''}`}>{showAdvancedHost && <Check />}</div>
                  <span className="tiny dim">Opções avançadas</span>
                </div>
              </div>
              {/* Três colunas com a mesma estrutura: rótulo, controle e uma linha de explicação. */}
              <div className="deck-cols">
                <div className="deck-col deck-mode">
                  <div className="label">Modo</div>
                  <div className="seg full">
                    {CONTENT_MODES.map((m) => (
                      <button key={m.id} className={activeMode === m.id ? 'on' : ''} onClick={() => pickContentMode(m.id)}>{m.label}</button>
                    ))}
                  </div>
                  <div className="deck-hint">{CONTENT_MODES.find((m) => m.id === activeMode)?.hint}</div>
                </div>

                <div className="deck-col">
                  <div className="label">Qualidade</div>
                  <ResolutionPicker short value={activeRes} onChange={pickResolution} />
                  <div className="deck-hint">Até {hostReq.fps} fps · {(hostReq.bitrateKbps / 1000).toFixed(1).replace('.', ',')} Mbps por pessoa</div>
                </div>

                <div className="deck-col">
                  <div className="label">Áudio</div>
                  <AudioPicker req={hostReq} onChange={(a) => void applyHostUpdate({ ...hostReq, ...a })} />
                  {hostStatus?.audio.length ? (
                    <div className="deck-volumes">
                      {hostStatus.audio.map((a) => (
                        <div key={a.name} className="row" title={`Volume de ${a.name} na transmissão`}>
                          <span className="ellipsis tiny dim deck-app">{a.name}</span>
                          <div className="grow"><Meter peak={a.peak} /></div>
                          <input style={{ width: 70 }} type="range" min={0} max={150} value={Math.round((gains[a.name] ?? 1) * 100)}
                            onChange={(e) => {
                              const g = Number(e.target.value) / 100;
                              setGains((x) => ({ ...x, [a.name]: g }));
                              api.setSourceGain(a.name, g);
                            }} />
                        </div>
                      ))}
                    </div>
                  ) : <div className="deck-hint">Ninguém ouve o seu PC agora</div>}
                </div>
              </div>

              {showAdvancedHost && (
                <div className="adv-drawer modal-anim">
                  <div className="metrics">
                    <Metric label="Quadros" value={hostStatus ? hostStatus.fps.toFixed(0) : '—'} unit={hostStatus ? `de ${hostStatus.sourceFps.toFixed(0)} fps` : ''} />
                    <Metric
                      label={hostStatus?.abrActive ? 'Bitrate (ABR ativo)' : 'Bitrate'}
                      value={hostStatus ? (hostStatus.kbps / 1000).toFixed(1) : '—'}
                      unit={hostStatus?.abrActive ? `de ${(hostStatus.targetKbps / 1000).toFixed(1)} Mbps` : 'Mbps'}
                    />
                    <Metric label="Seu upload" value={hostStatus ? (hostStatus.uploadKbps / 1000).toFixed(1) : '—'}
                      unit={hostStatus ? `Mbps · ${hostStatus.directCount} direto${hostStatus.directCount === 1 ? '' : 's'}` : ''} />
                    <Metric label="Encode" value={hostStatus ? hostStatus.encodeMs.toFixed(1) : '—'} unit="ms" title={hostStatus?.encoder} />
                  </div>

                  <div className="adv-sliders">
                    <div className="row" style={{ gap: 10 }}>
                      <span className="tiny dim">Quadros:</span>
                      <div className="seg">
                        <button className={hostReq.fps === 30 ? 'on' : ''} onClick={() => void applyHostUpdate({ ...hostReq, fps: 30 })}>30 fps</button>
                        <button className={hostReq.fps === 60 ? 'on' : ''} onClick={() => void applyHostUpdate({ ...hostReq, fps: 60 })}>60 fps</button>
                      </div>
                    </div>
                    <div className="row grow" style={{ gap: 10 }}>
                      <span className="tiny dim" style={{ whiteSpace: 'nowrap' }}>Teto de Bitrate</span>
                      <input className="grow" type="range" min={1000} max={20000} step={500} value={hostReq.bitrateKbps}
                        onChange={(e) => setBitrate(Number(e.target.value))} />
                      <span className="mono dim small" style={{ width: 62, textAlign: 'right' }}>{(hostReq.bitrateKbps / 1000).toFixed(1)} Mbps</span>
                    </div>
                  </div>
                </div>
              )}
            </div>
          )}

          {pip && (
            <div className="pip-bar chrome">
              <Move width={13} className="dim" />
              <span className="ellipsis grow">Arraste para mover</span>
              <button className="icon-btn sm" title="Voltar ao tamanho normal" onClick={() => void togglePip()}><Pip /></button>
              <button className="icon-btn sm" title="Sair da sala" onClick={() => void handleLeave()}><X /></button>
            </div>
          )}
        </section>

        {showSidebar && !fullscreen && !pip && (
          <aside className={`room-side ${sideTab === 'chat' ? 'chat-open' : ''}`}>
            <div className="side-tabs">
              <button className={sideTab === 'people' ? 'on' : ''} onClick={() => setSideTab('people')}><Users width={14} /> Pessoas · {members.length || 1}</button>
              <button className={sideTab === 'chat' ? 'on' : ''} onClick={() => setSideTab('chat')}>
                <Chat width={14} /> Chat{unread > 0 && <span className="count">{unread > 9 ? '9+' : unread}</span>}
              </button>
            </div>
            {isOwner && pending.length > 0 && (
              <div className="section">
                <div className="label">Pedindo para entrar · {pending.length}</div>
                {pending.map((p) => (
                  <div key={p.id} className="request">
                    <div className="row">
                      <Avatar nick={p.name} color={p.color} size={28} />
                      <div className="grow">
                        <div className="ellipsis" style={{ fontWeight: 600 }}>{p.name}</div>
                        <div className="dim tiny">quer entrar na sala</div>
                      </div>
                    </div>
                    <div className="row">
                      <button className="btn sm ghost grow" onClick={() => void api.respondJoin(p.id, false)}>Recusar</button>
                      <button className="btn sm primary grow" onClick={() => void api.respondJoin(p.id, true)}>Aceitar</button>
                    </div>
                  </div>
                ))}
              </div>
            )}

            {sideTab === 'chat' ? (
              <RoomChat
                messages={chat}
                onSend={(t) => api.sendRoomChat(t)}
                blocked={!extras ? null : !extras.available ? 'Quem criou a sala usa uma versão do ArcaCast sem chat. O chat aparece quando a pessoa atualizar.' : null}
                missing={extras?.available ? members.filter((m) => !extras.capable.includes(m.id)).map((m) => m.name) : []}
                notify={notify}
              />
            ) : (<>
            <div className="section">
              <div className="section-head">
                <div className="row"><Users width={15} className="dim" /><div className="label">Na sala · {members.length || 1}</div></div>
              </div>
              <div className="col" style={{ gap: 2, margin: '0 -4px' }}>
                {members.map((m) => {
                  const isStreaming = room?.streams.some((s) => s.streamerId === m.id);
                  const viewerDetail = hostStatus?.members.find((vm) => vm.id === m.id);
                  const me = m.id === info.id;
                  const contact = contacts.find((c) => c.id === m.id);
                  return (
                    <div key={m.id} className="member">
                      <Avatar nick={m.name} color={m.color} size={28} />
                      <div className="grow">
                        <div className="row" style={{ gap: 6 }}>
                          <span className="ellipsis small" style={{ fontWeight: 500 }}>
                            {m.name}{me ? ' (você)' : ''}
                          </span>
                          {isStreaming && <span className="live-badge" style={{ height: 16, fontSize: 9, padding: '0 5px' }}>TELA</span>}
                        </div>
                        <div className="faint tiny ellipsis">
                          {m.isOwner ? 'Anfitrião' : m.direct ? `P2P · ${m.rttMs} ms` : `Ponte · ${m.rttMs} ms`}
                          {viewerDetail?.via ? ` · via ${viewerDetail.via}` : ''}
                          {viewerDetail && viewerDetail.quality !== 'original' ? ` · ${QUALITY_LABEL[viewerDetail.quality]}` : ''}
                          {viewerDetail?.relayBlocked ? ' · abrindo caminho direto' : ''}
                        </div>
                      </div>
                      {!me && (
                        <div className="member-icons">
                          {isOwner && (
                            <button className="icon-btn sm kick" title={`Remover ${m.name} da sala`}
                              onClick={() => { void api.kick(m.id); notify(`${m.name} foi removido da sala.`); }}><X /></button>
                          )}
                          {!contact ? (
                            <button className="icon-btn sm" title={`Adicionar ${m.name} aos contatos`} onClick={() => onAddContact(m.code, m.name)}><UserPlus /></button>
                          ) : contact.pending || contact.awaiting ? (
                            <button className="icon-btn sm" title={`Pedido enviado, falta ${m.name} aceitar. Clique para pedir de novo.`}
                              onClick={() => onAddContact(m.code, m.name)}><Clock /></button>
                          ) : (
                            <button className="icon-btn sm" title={`Conversar com ${m.name}`} onClick={() => onOpenChat(contact.id)}><Chat /></button>
                          )}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>

            {isOwner && (
              <div className="section">
                <div className="label">Quem pode entrar</div>
                <select
                  className="input"
                  value={room?.policy ?? hostReq?.policy ?? 'contacts'}
                  onChange={(e) => {
                    const p = e.target.value as Policy;
                    void api.setRoomPolicy(p);
                    if (hostReq) onHostReqChange({ ...hostReq, policy: p });
                  }}
                >
                  <option value="contacts">Contatos entram, outros pedem</option>
                  <option value="ask">Todos pedem para entrar</option>
                  <option value="open">Qualquer um com o código</option>
                </select>
              </div>
            )}

            {isOwner && room && (
              <div className="section">
                <div className="label">Senha da sala</div>
                <PasswordField
                  value={newPassword}
                  onChange={setNewPassword}
                  placeholder={room.hasPassword ? 'Nova senha' : 'Sem senha'}
                  onEnter={() => {
                    if (!newPassword.trim()) return;
                    void api.setRoomPassword(newPassword.trim()).then(() => { setNewPassword(''); notify('Senha da sala definida.'); refreshAll(); });
                  }}
                />
                <div className="row">
                  <button className="btn sm grow" disabled={!newPassword.trim()}
                    onClick={() => void api.setRoomPassword(newPassword.trim()).then(() => { setNewPassword(''); notify('Senha da sala definida.'); refreshAll(); })}>
                    {room.hasPassword ? 'Trocar senha' : 'Definir senha'}
                  </button>
                  {room.hasPassword && (
                    <button className="btn sm ghost grow"
                      onClick={() => void api.setRoomPassword(null).then(() => { notify('A sala não tem mais senha.'); refreshAll(); })}>
                      Tirar senha
                    </button>
                  )}
                </div>
                <div className="faint tiny">
                  {room.hasPassword ? 'Quem já está na sala continua. Quem entrar agora precisa da senha.' : 'Com senha, só entra quem digitar a senha certa.'}
                </div>
              </div>
            )}
            </>)}
          </aside>
        )}
      </div>
    </div>
  );
}

function Metric({ label, value, unit, title }: { label: string; value: string; unit?: string; title?: string }) {
  return (
    <div className="panel metric" title={title}>
      <div className="label">{label}</div>
      <div className="ellipsis"><span className="v">{value}</span>{unit && <span className="u">{unit}</span>}</div>
    </div>
  );
}
