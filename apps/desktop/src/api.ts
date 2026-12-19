import { invoke as tauriInvoke, Channel as TauriChannel } from '@tauri-apps/api/core';
import { isTauri, MockChannel, mockInvoke } from './mock';

const invoke = <T,>(cmd: string, args?: Record<string, unknown>): Promise<T> =>
  (isTauri ? tauriInvoke<T>(cmd, args) : (mockInvoke(cmd, args) as Promise<T>));

export const Channel = (isTauri ? TauriChannel : MockChannel) as unknown as typeof TauriChannel;
export type Channel<T> = TauriChannel<T>;

export interface Profile { nick: string; color: string }
export interface AppInfo { id: string; code: string; profile: Profile; version: string }
export interface Target {
  id: string; kind: 'monitor' | 'window' | 'camera'; title: string; appName: string; icon: string | null;
  width: number; height: number; appRootPid: number; minimized: boolean;
}
export interface AudioApp { pid: number; name: string; exe: string; icon: string | null; active: boolean; peak: number }
export interface Contact {
  id: string; code: string; nick: string; color: string;
  online: boolean; live: string | null; roomCode: string | null; viewers: number; streams: number; direct: boolean;
  /** Pedido de amizade enviado e ainda sem resposta. */
  pending?: boolean;
  /** O amigo está online e recebeu o pedido, mas ainda não aceitou. */
  awaiting?: boolean;
  /** Status escolhido pelo amigo; vazio = offline ou versão antiga, sem status nem mensagens. */
  availability?: Availability | null;
}
export type Availability = 'online' | 'away' | 'busy' | 'offline';
export interface ChatMsg { mine: boolean; text: string; at: number }
export interface Chat { messages: ChatMsg[]; unread: number }
export type OverlayPos = 'top-left' | 'top' | 'top-right' | 'bottom-left' | 'bottom' | 'bottom-right';
export type OverlayStyle = 'auto' | 'full' | 'compact' | 'dot';
export interface OverlayCfg {
  enabled: boolean; position: OverlayPos; style: OverlayStyle; opacity: number; notifyPeople: boolean;
}
export interface Prefs { availability: Availability; autoAwayMin: number; overlay: OverlayCfg }
export interface FriendRequest { id: string; code: string; nick: string; color: string }
export interface RoomMember {
  id: string; name: string; color: string; via: string | null; quality: Quality; direct: boolean; rttMs: number;
  kbps?: number; dropped?: number; relayBlocked?: boolean;
}
export interface RoomParticipant {
  id: string; code: string; name: string; color: string; isOwner: boolean; direct: boolean; rttMs: number;
}
export interface RoomStream {
  streamerId: string; streamerCode: string; streamerName: string; streamerColor: string;
  title: string; codec: 'H264' | 'Hevc' | 'Av1'; width: number; height: number; fps: number;
  hasAudio: boolean; viewers: number;
}
export interface JoinRequest { id: string; name: string; color: string }
export type Policy = 'contacts' | 'ask' | 'open';

export interface RoomStatus {
  roomId: string;
  roomCode: string;
  ownerName: string;
  isOwner: boolean;
  /** A sala tem senha (anfitrião: definida por ele; participante: entrou digitando a senha). */
  hasPassword?: boolean;
  policy: Policy;
  maxStreams: number;
  commonCodecs: ('h264' | 'hevc' | 'av1')[];
  members: RoomParticipant[];
  streams: RoomStream[];
  pending: JoinRequest[];
}

export interface HostStatus {
  title: string; width: number; height: number; encoder: string; fps: number; sourceFps: number;
  kbps: number; targetKbps: number; effectiveKbps: number; abrActive: boolean;
  encodeMs: number; keyframes: number; economyActive: boolean; economyKbps: number;
  mediumActive: boolean; mediumKbps: number;
  error: string | null; sourcePaused: boolean;
  /** Erro com aviso próprio na interface. */
  errorKind: 'camera_privacy' | 'camera_busy' | null;
  audio: { name: string; peak: number }[];
  members: RoomMember[]; directCount: number; uploadKbps: number;
  pending: JoinRequest[]; policy: Policy; maxDirect: number;
}
export interface ViewerStatus {
  connected: boolean; direct: boolean; relayBlocked: boolean; rttMs: number; fps: number; kbps: number;
  videoLatencyMs: number; audioBufferMs: number; audioLost: number; audioRecovered: number; ended: string | null;
  viaRelay: boolean; relayingTo: number;
  /** Camada que este espectador está recebendo. */
  quality: Quality;
  /** O host rebaixou este espectador (720p ou 480p) automaticamente (ABR). */
  autoLayer?: boolean;
  /** Atraso que a reprodução está usando para a imagem sair lisa. */
  smoothMs?: number;
  /** Trocando de caminho: a ponte caiu ou o caminho direto ainda não abriu. */
  reconnecting?: boolean;
}
export interface StreamInfo {
  type: 'info'; title: string;
  video: { codec: 'H264' | 'Hevc' | 'Av1'; width: number; height: number; fps: number; bitrateKbps: number; encoder: string } | null;
  audio: { sources: string[]; bitrateKbps: number } | null;
}
export type StreamEvent =
  | StreamInfo
  | { type: 'ended'; reason: string }
  | { type: 'pending' }
  | { type: 'roster'; members: RoomMember[] };

export interface HostReq {
  targetId: string;
  audio: { pid: number; name: string; gain: number }[];
  excludePid: number | null;
  codec: 'h264' | 'hevc' | 'av1';
  height: number; fps: number; bitrateKbps: number; showCursor: boolean;
  maxDirect: number; policy: Policy;
  contentMode?: ContentMode;
  /** Senha da sala aberta junto com a transmissão (vazia = sem senha). */
  password?: string | null;
}
/** Mensagem do chat da sala (só na memória enquanto a sala existe). */
export interface RoomChatMsg { from: string; name: string; color: string; text: string; at: number; mine: boolean }
/** Desenho ou ping. Coordenadas de 0 a 65535 relativas ao quadro de vídeo. */
export type MarkData =
  | { kind: 'stroke'; stroke: number; points: [number, number][]; last: boolean }
  | { kind: 'ping'; x: number; y: number }
  | { kind: 'clear' };
export interface MarkEvent { from: string; name: string; color: string; stream: string; mark: MarkData }
export interface RoomExtras {
  /** Quem criou a sala tem uma versão com chat e desenhos. */
  available: boolean;
  /** Quem na sala vê o chat e os desenhos (os outros estão numa versão antiga). */
  capable: string[];
  /** Transmissões em que quem transmite desligou desenhos e pings. */
  marksOff: string[];
  myMarksAllowed: boolean;
  chat: RoomChatMsg[];
}
export interface UpdateInfo { version: string; currentVersion: string; notes: string | null; date: string | null }
export type UpdateEvent =
  | { kind: 'progress'; downloaded: number; total: number }
  | { kind: 'verifying' }
  | { kind: 'installing' }
  | { kind: 'error'; message: string };
/** Camada recebida: a original de quem transmite, 720p ou 480p. */
export type Quality = 'original' | 'medium' | 'economy';
export type CloseAction = 'ask' | 'tray' | 'quit';
export type ContentMode = 'reading' | 'games' | 'movies';
export type ResId = '720p' | '1080p' | 'native';

export const api = {
  appInfo: () => invoke<AppInfo>('app_info'),
  setProfile: (nick: string, color: string) => invoke<void>('set_profile', { nick, color }),
  setDecoders: (codecs: string[]) => invoke<void>('set_decoders', { codecs }),
  listTargets: () => invoke<Target[]>('list_targets'),
  targetThumbnail: (id: string) => invoke<string | null>('target_thumbnail', { id }),
  listAudioApps: () => invoke<AudioApp[]>('list_audio_apps'),
  createRoom: (policy?: Policy, password?: string) =>
    invoke<RoomStatus>('create_room', { policy: policy ?? null, password: password || null }),
  joinRoom: (code: string, password?: string) => invoke<RoomStatus>('join_room', { code, password: password || null }),
  setRoomPassword: (password: string | null) => invoke<void>('set_room_password', { password: password || null }),
  leaveRoom: () => invoke<void>('leave_room'),
  roomStatus: () => invoke<RoomStatus | null>('room_status'),
  setRoomPolicy: (policy: Policy) => invoke<void>('set_room_policy', { policy }),
  startHost: (req: HostReq) => invoke<void>('start_host', { req }),
  updateHost: (req: HostReq) => invoke<void>('update_host', { req }),
  stopHost: () => invoke<void>('stop_host'),
  subscribeHostPreview: (video: Channel<ArrayBuffer>, events: Channel<StreamEvent>, token?: number) =>
    invoke<void>('subscribe_host_preview', { video, events, token: token ?? null }),
  stopHostPreview: (token?: number) => invoke<void>('stop_host_preview', { token: token ?? null }),
  requestPreviewKeyframe: () => invoke<void>('request_preview_keyframe'),
  hostStatus: () => invoke<HostStatus | null>('host_status'),
  setHostBitrate: (kbps: number) => invoke<void>('set_host_bitrate', { kbps }),
  setSourceGain: (name: string, gain: number) => invoke<void>('set_source_gain', { name, gain }),
  respondJoin: (id: string, accept: boolean) => invoke<void>('respond_join', { id, accept }),
  kick: (id: string) => invoke<void>('kick', { id }),
  watch: (code: string, quality: Quality, video: Channel<ArrayBuffer>, events: Channel<StreamEvent>) =>
    invoke<void>('watch', { code, quality, video, events }),
  setWatchQuality: (code: string, quality: Quality) => invoke<boolean>('set_watch_quality', { code, quality }),
  stopWatch: (code?: string) => invoke<void>('stop_watch', { code: code ?? null }),
  viewerStatus: (code?: string) => invoke<ViewerStatus | null>('viewer_status', { code: code ?? null }),
  setVolume: (volume: number, code?: string) => invoke<void>('set_volume', { volume, code: code ?? null }),
  requestKeyframe: (code?: string) => invoke<void>('request_keyframe', { code: code ?? null }),
  listContacts: () => invoke<Contact[]>('list_contacts'),
  addContact: (code: string, nick?: string) => invoke<void>('add_contact', { code, nick: nick ?? null }),
  removeContact: (id: string) => invoke<void>('remove_contact', { id }),
  listFriendRequests: () => invoke<FriendRequest[]>('list_friend_requests'),
  respondFriendRequest: (id: string, accept: boolean) => invoke<void>('respond_friend_request', { id, accept }),
  getPrefs: () => invoke<Prefs>('get_prefs'),
  setAvailability: (availability: Availability) => invoke<void>('set_availability', { availability }),
  setAutoAway: (minutes: number) => invoke<void>('set_auto_away', { minutes }),
  setOverlay: (overlay: OverlayCfg) => invoke<void>('set_overlay', { overlay }),
  listChats: () => invoke<Record<string, Chat>>('list_chats'),
  sendChat: (id: string, text: string) => invoke<void>('send_chat', { id, text }),
  readChat: (id: string) => invoke<void>('read_chat', { id }),
  clearChat: (id: string) => invoke<void>('clear_chat', { id }),
  showMain: () => invoke<void>('show_main'),
  getCloseAction: () => invoke<CloseAction>('get_close_action'),
  setCloseAction: (action: CloseAction) => invoke<void>('set_close_action', { action }),
  hideToTray: () => invoke<void>('hide_to_tray'),
  logUi: (level: 'info' | 'warn' | 'error', message: string) => invoke<void>('log_ui', { level, message }),
  diagnostics: (ui?: string) => invoke<string>('diagnostics', { ui: ui ?? null }),
  openLogs: () => invoke<void>('open_logs'),
  openCameraPrivacy: () => invoke<void>('open_camera_privacy'),
  checkUpdate: () => invoke<UpdateInfo | null>('check_update'),
  installUpdate: (cb: (e: UpdateEvent) => void) => {
    const ch = new Channel<UpdateEvent>();
    ch.onmessage = cb;
    return invoke<void>('install_update', { onEvent: ch });
  },
  getAutoUpdate: () => invoke<boolean>('get_auto_update'),
  setAutoUpdate: (enabled: boolean) => invoke<void>('set_auto_update', { enabled }),
  quit: () => invoke<void>('quit_app'),
  roomExtras: () => invoke<RoomExtras>('room_extras'),
  sendRoomChat: (text: string) => invoke<void>('send_room_chat', { text }),
  sendMark: (stream: string, mark: MarkData) => invoke<void>('send_mark', { stream, mark }),
  setMarksAllowed: (allowed: boolean) => invoke<void>('set_marks_allowed', { allowed }),
  recentMarks: () => invoke<MarkEvent[]>('recent_marks'),
};

/** Perfis simplificados de transmissão pensados para uso imediato sem termos técnicos. */
export const CONTENT_MODES: {
  id: ContentMode;
  label: string;
  hint: string;
  fps: number;
  kbpsByRes: Record<ResId, number>;
}[] = [
  {
    id: 'reading',
    label: 'Navegação / Leitura',
    hint: 'Textos nítidos · gasta pouca internet',
    fps: 30,
    kbpsByRes: { '720p': 2000, '1080p': 3200, native: 5000 },
  },
  {
    id: 'games',
    label: 'Games',
    hint: '60 fps fluido · menor atraso',
    fps: 60,
    kbpsByRes: { '720p': 4500, '1080p': 7000, native: 10000 },
  },
  {
    id: 'movies',
    label: 'Filmes',
    hint: 'Cores e movimento suaves',
    fps: 60,
    kbpsByRes: { '720p': 5500, '1080p': 8500, native: 12500 },
  },
];

export const RESOLUTIONS: { id: ResId; label: string; height: number }[] = [
  { id: '720p', label: '720p · Leve', height: 720 },
  { id: '1080p', label: '1080p · Full HD', height: 1080 },
  { id: 'native', label: 'Nativa', height: 2160 },
];

export function resIdForHeight(h: number): ResId {
  if (h <= 720) return '720p';
  if (h <= 1080) return '1080p';
  return 'native';
}

export function calcStreamParams(mode: ContentMode, res: ResId) {
  const m = CONTENT_MODES.find((x) => x.id === mode) ?? CONTENT_MODES[1];
  const r = RESOLUTIONS.find((x) => x.id === res) ?? RESOLUTIONS[1];
  return { height: r.height, fps: m.fps, kbps: m.kbpsByRes[res], resLabel: r.id === 'native' ? 'Nativa' : r.id };
}
