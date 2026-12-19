// Dados fictícios para pré-visualizar a UI no navegador (`npm run dev`, fora do Tauri).
import type { AppInfo, AudioApp, Contact, HostStatus, MarkEvent, RoomChatMsg, RoomStatus, Target, ViewerStatus } from './api';

export const isTauri = '__TAURI_INTERNALS__' in window;
/** Eventos falsos da sala (chat e desenhos) na prévia do navegador. */
export const mockBus = new EventTarget();
const mockEmit = (name: string, detail: unknown) => mockBus.dispatchEvent(new CustomEvent(name, { detail }));
let roomChat: RoomChatMsg[] = [
  { from: '2', name: 'Rafa', color: '#6EA8FE', text: 'bora, entrei', at: Date.now() - 240000, mine: false },
  { from: '1', name: 'Babi', color: '#C792EA', text: 'olha esse link: https://example.com/patch-notes', at: Date.now() - 120000, mine: false },
];
let marksAllowed = true;

// `?marks` na URL: a Babi desenha e pinga na tela dela de tempos em tempos, e o Rafa manda mensagens.
if (!isTauri && location.search.includes('marks')) {
  let n = 0;
  setInterval(() => {
    n++;
    if (n % 3 === 0) {
      mockEmit('room-mark', { from: '2', name: 'Rafa', color: '#6EA8FE', stream: '1', mark: { kind: 'ping', x: 20000 + (n * 7000) % 30000, y: 24000 } } satisfies MarkEvent);
    } else {
      const stroke = n;
      const pts: [number, number][] = Array.from({ length: 24 }, (_, i) => [12000 + i * 1500, 40000 + Math.round(Math.sin(i / 3) * 6000)]);
      mockEmit('room-mark', { from: '1', name: 'Babi', color: '#C792EA', stream: '1', mark: { kind: 'stroke', stroke, points: pts, last: true } } satisfies MarkEvent);
    }
    if (n % 5 === 0) {
      const m: RoomChatMsg = { from: '2', name: 'Rafa', color: '#6EA8FE', text: `mensagem de teste ${n}`, at: Date.now(), mine: false };
      roomChat = [...roomChat, m];
      mockEmit('room-chat', m);
    }
  }, 2500);
}

const svg = (body: string, w = 480, h = 270) =>
  `data:image/svg+xml;utf8,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} ${h}">${body}</svg>`)}`;
const shot = (bg: string, accent: string, label: string) => svg(
  `<rect width="480" height="270" fill="${bg}"/><rect y="0" width="480" height="22" fill="#202328"/>` +
  `<rect x="24" y="44" width="300" height="170" rx="6" fill="${accent}" opacity=".85"/>` +
  `<rect x="340" y="44" width="116" height="16" rx="3" fill="#ffffff22"/><rect x="340" y="70" width="90" height="10" rx="3" fill="#ffffff18"/>` +
  `<rect x="340" y="88" width="104" height="10" rx="3" fill="#ffffff18"/><text x="36" y="200" font-family="Segoe UI" font-size="18" fill="#fff" opacity=".9">${label}</text>`,
);
const icon = (c: string, letter: string) => svg(`<rect width="32" height="32" rx="7" fill="${c}"/><text x="16" y="22" text-anchor="middle" font-family="Segoe UI" font-weight="700" font-size="17" fill="#fff">${letter}</text>`, 32, 32);

const info: AppInfo = {
  id: 'f'.repeat(64),
  code: 'ARCA-a4r2kq7mzt3xb5nfy6wcuhe2jdpv9sl4gqo7rx3tkm5ab2nzc6dwe',
  profile: { nick: 'Kyo', color: '#FF5500' },
  version: '1.0.1',
};
let contacts: Contact[] = [
  { id: '1', code: 'ARCA-1', nick: 'Babi', color: '#C792EA', availability: 'online', online: true, live: 'Final do Brasileirão (+1 tela)', roomCode: 'ARCA-1', viewers: 5, streams: 2, direct: true },
  { id: '2', code: 'ARCA-2', nick: 'Rafa', color: '#6EA8FE', online: true, live: 'Final do Brasileirão (+1 tela)', roomCode: 'ARCA-1', viewers: 5, streams: 2, direct: true },
  { id: '3', code: 'ARCA-3', nick: 'Duda', color: '#7EE0B5', online: true, live: null, roomCode: null, viewers: 0, streams: 0, direct: true, availability: 'busy' },
  { id: '8', code: 'ARCA-8', nick: 'Nando', color: '#E8E9EC', online: true, live: null, roomCode: null, viewers: 0, streams: 0, direct: true, availability: 'away' },
  { id: '4', code: 'ARCA-4', nick: 'Thiago', color: '#F2C94C', online: false, live: null, roomCode: null, viewers: 0, streams: 0, direct: false },
  { id: '5', code: 'ARCA-5', nick: 'Marina', color: '#7EE0B5', online: false, live: null, roomCode: null, viewers: 0, streams: 0, direct: false, awaiting: true },
  { id: '6', code: 'ARCA-6', nick: 'Leo', color: '#6EA8FE', online: false, live: null, roomCode: null, viewers: 0, streams: 0, direct: false, pending: true },
];
let friendRequests = [{ id: '7', code: 'ARCA-7', nick: 'Lu', color: '#FF7A90' }];
const chrome = icon('#3B82F6', 'C');
const targets: Target[] = [
  { id: 'w:1', kind: 'window', title: 'Final do Brasileirão AO VIVO - YouTube - Google Chrome', appName: 'Google Chrome', icon: chrome, width: 0, height: 0, appRootPid: 100, minimized: false },
  { id: 'w:2', kind: 'window', title: 'League of Legends (TM) Client', appName: 'League of Legends', icon: icon('#C8A44D', 'L'), width: 0, height: 0, appRootPid: 200, minimized: false },
  { id: 'w:3', kind: 'window', title: '#geral | Arca - Discord', appName: 'Discord', icon: icon('#5865F2', 'D'), width: 0, height: 0, appRootPid: 300, minimized: false },
  { id: 'm:1', kind: 'monitor', title: 'Monitor 1', appName: 'Principal', icon: null, width: 2560, height: 1440, appRootPid: 0, minimized: false },
  { id: 'c:1', kind: 'camera', title: 'Logitech C920', appName: 'Câmera', icon: null, width: 0, height: 0, appRootPid: 0, minimized: false },
];
const thumbs: Record<string, string> = {
  'w:1': shot('#0f0f0f', '#c4302b', 'Brasileirão · 2º tempo'),
  'w:2': shot('#0a1428', '#c8a44d', 'Partida encontrada'),
  'w:3': shot('#313338', '#5865F2', '#geral'),
  'm:1': shot('#101418', '#FF5500', 'Área de trabalho'),
};
const t0 = performance.now();
const wave = (f: number) => Math.max(0, Math.sin((performance.now() - t0) / 1000 * f)) * 0.6;
const apps = (): AudioApp[] => [
  { pid: 100, name: 'Google Chrome', exe: 'chrome.exe', icon: chrome, active: true, peak: wave(3) },
  { pid: 200, name: 'League of Legends', exe: 'League of Legends.exe', icon: icon('#C8A44D', 'L'), active: true, peak: wave(5) },
  { pid: 300, name: 'Discord', exe: 'Discord.exe', icon: icon('#5865F2', 'D'), active: true, peak: wave(1.3) * 0.5 },
  { pid: 400, name: 'Spotify', exe: 'Spotify.exe', icon: icon('#1DB954', 'S'), active: false, peak: 0 },
  { pid: 500, name: 'Visual Studio Code', exe: 'Code.exe', icon: icon('#007ACC', 'V'), active: false, peak: 0 },
];
let pending = [{ id: 'p1', name: 'Lu', color: '#FF7A90' }];
let mockHosting = false;
let mockAudio = ['Google Chrome'];

const roomSnap = (): RoomStatus => ({
  roomId: info.id,
  roomCode: info.code,
  ownerName: 'Kyo',
  isOwner: true,
  hasPassword: !!roomPassword,
  policy: 'contacts',
  maxStreams: 2,
  commonCodecs: ['h264', 'hevc', 'av1'],
  members: [
    { id: info.id, code: info.code, name: 'Kyo', color: '#FF5500', isOwner: true, direct: true, rttMs: 0 },
    { id: '1', code: 'ARCA-1', name: 'Babi', color: '#C792EA', isOwner: false, direct: true, rttMs: 14 },
    { id: '2', code: 'ARCA-2', name: 'Rafa', color: '#6EA8FE', isOwner: false, direct: true, rttMs: 22 },
    { id: '9', code: 'ARCA-9', name: 'Gabriel', color: '#F2C94C', isOwner: false, direct: true, rttMs: 31 },
  ],
  streams: [
    ...(mockHosting ? [{
      streamerId: info.id, streamerCode: info.code, streamerName: 'Kyo', streamerColor: '#FF5500',
      title: 'Final do Brasileirão AO VIVO', codec: 'H264' as const, width: 1920, height: 1080, fps: 60, hasAudio: true, viewers: 2,
    }] : []),
    {
      streamerId: '1', streamerCode: 'ARCA-1', streamerName: 'Babi', streamerColor: '#C792EA',
      title: 'League of Legends — SoloQ', codec: 'H264' as const, width: 1920, height: 1080, fps: 60, hasAudio: true, viewers: 2,
    },
  ],
  pending,
});

const host = (): HostStatus | null => mockHosting ? ({
  title: 'Final do Brasileirão AO VIVO',
  width: 1920, height: 1080, encoder: 'AMDh264Encoder', fps: 59.9, sourceFps: 60,
  kbps: 6800, targetKbps: 7000, effectiveKbps: 7000, abrActive: false,
  encodeMs: 4.8, keyframes: 3, economyActive: false, economyKbps: 0, mediumActive: false, mediumKbps: 0,
  error: null, errorKind: null, sourcePaused: false,
  audio: mockAudio.map((name) => ({ name, peak: wave(3) })),
  members: [
    { id: '1', name: 'Babi', color: '#C792EA', via: null, quality: 'original', direct: true, rttMs: 14, kbps: 6750 },
    { id: '2', name: 'Rafa', color: '#6EA8FE', via: null, quality: 'original', direct: true, rttMs: 22, kbps: 6700 },
  ],
  directCount: 2, uploadKbps: 13600, pending, policy: 'contacts', maxDirect: 4,
}) : null;

const viewer: ViewerStatus = {
  connected: true, direct: true, relayBlocked: false, rttMs: 18, fps: 60, kbps: 6800,
  videoLatencyMs: 19, audioBufferMs: 40, audioLost: 0, audioRecovered: 0, ended: null,
  viaRelay: false, relayingTo: 1, quality: 'original', autoLayer: false,
};
// Pré-visualização do aviso de rebaixamento automático: abra a UI com ?auto720 ou ?autoeco na URL.
if (typeof location !== 'undefined' && location.search.includes('auto720')) {
  Object.assign(viewer, { quality: 'medium', autoLayer: true });
} else if (typeof location !== 'undefined' && location.search.includes('autoeco')) {
  Object.assign(viewer, { quality: 'economy', autoLayer: true });
}
// Pré-visualização dos avisos de câmera de quem transmite: ?campriv ou ?cambusy na URL.
const CAMERA_PREVIEW = typeof location === 'undefined' ? null
  : location.search.includes('campriv') ? {
    error: 'O Windows está bloqueando a câmera. Libere em Configurações > Privacidade e segurança > Câmera ("Acesso à câmera" e "Permitir que aplicativos da área de trabalho acessem a câmera").',
    errorKind: 'camera_privacy' as const,
  } : location.search.includes('cambusy') ? {
    error: 'A câmera não ligou: outro app (Discord, Teams, navegador, app Câmera) pode estar usando ela. Feche o outro app; a transmissão tenta de novo sozinha.',
    errorKind: 'camera_busy' as const,
  } : null;
// Pré-visualização da espera pelo caminho direto: ?sempath (abrindo) na URL.
if (typeof location !== 'undefined' && location.search.includes('sempath')) Object.assign(viewer, { relayBlocked: true });
let prefs = { availability: 'online', autoAwayMin: 10, overlay: { enabled: true, position: 'top', style: 'auto', opacity: 100, notifyPeople: true } };
const chats: Record<string, { messages: { mine: boolean; text: string; at: number }[]; unread: number }> = {
  '1': { unread: 2, messages: [
    { mine: true, text: 'Vai abrir a live hoje?', at: Date.now() - 600000 },
    { mine: false, text: 'Daqui a pouco!', at: Date.now() - 420000 },
    { mine: false, text: 'Entra lá quando puder', at: Date.now() - 400000 },
  ] },
  '3': { unread: 0, messages: [{ mine: false, text: 'Entra aqui na transmissão! ARCA-zzr2kq7mzt3xb5nfy6wcuhe2jdpv7sl4gqo7rx3tkm5ab2nzc6dw', at: Date.now() - 200000 }] },
};
let closeAction = 'ask';
let roomPassword: string | null = null;
let autoUpdate = true;

export class MockChannel<T> {
  onmessage: (msg: T) => void = () => {};
}

const activeStreams = new Map<string, number>();

async function mockStreamFeed(key: string, args: Record<string, unknown>) {
  const video = args.video as MockChannel<ArrayBuffer>;
  const events = args.events as MockChannel<unknown>;
  const token = (activeStreams.get(key) ?? 0) + 1;
  activeStreams.set(key, token);
  const res = await fetch('/dev-assets/pattern.h264.arcv').catch(() => null);
  if (!res?.ok) { events.onmessage({ type: 'ended', reason: 'clipe de teste ausente (dev-assets/)' }); return; }
  const buf = await res.arrayBuffer();
  const dv = new DataView(buf);
  const width = dv.getUint16(5, true), height = dv.getUint16(7, true), fps = dv.getUint8(9);
  events.onmessage({ type: 'info', title: 'ArcaCast Stream', video: { codec: 'H264', width, height, fps, bitrateKbps: 6000, encoder: 'HW' }, audio: { sources: ['chrome'], bitrateKbps: 128 } });
  const frames: { key: boolean; pts: bigint; data: Uint8Array }[] = [];
  for (let o = 10; o + 13 <= buf.byteLength;) {
    const len = dv.getUint32(o, true);
    frames.push({ key: dv.getUint8(o + 4) === 1, pts: dv.getBigInt64(o + 5, true), data: new Uint8Array(buf, o + 13, len) });
    o += 13 + len;
  }
  let seq = 0n;
  while (activeStreams.get(key) === token) {
    for (const f of frames) {
      if (activeStreams.get(key) !== token) return;
      const out = new Uint8Array(18 + f.data.length);
      const odv = new DataView(out.buffer);
      odv.setUint8(0, f.key ? 1 : 0);
      odv.setBigInt64(2, f.pts / 10n + seq * 1_000_000n, true);
      odv.setBigUint64(10, seq++, true);
      out.set(f.data, 18);
      video.onmessage(out.buffer);
      await new Promise((r) => setTimeout(r, 1000 / fps));
    }
  }
}

export async function mockInvoke(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
  await new Promise((r) => setTimeout(r, 20));
  switch (cmd) {
    case 'app_info': return info;
    case 'list_contacts': return contacts;
    case 'remove_contact': contacts = contacts.filter((c) => c.id !== args.id); return null;
    case 'add_contact': contacts = [...contacts, { id: '9', code: 'ARCA-9', nick: 'Gabriel', color: '#F2C94C', online: false, live: null, roomCode: null, viewers: 0, streams: 0, direct: false, awaiting: true }]; return null;
    case 'get_prefs': return structuredClone(prefs);
    case 'set_availability': prefs = { ...prefs, availability: String(args.availability) }; return null;
    case 'set_overlay': prefs = { ...prefs, overlay: args.overlay as typeof prefs.overlay }; return null;
    case 'set_auto_away': prefs = { ...prefs, autoAwayMin: Number(args.minutes) }; return null;
    case 'list_chats': return structuredClone(chats);
    case 'read_chat': if (chats[args.id as string]) chats[args.id as string].unread = 0; return null;
    case 'clear_chat': delete chats[args.id as string]; return null;
    case 'send_chat': (chats[args.id as string] ??= { messages: [], unread: 0 }).messages.push({ mine: true, text: String(args.text), at: Date.now() }); return null;
    case 'update_host': mockAudio = (args.req as { audio: { name: string }[] }).audio.map((a) => a.name); return null;
    case 'list_friend_requests': return friendRequests;
    case 'respond_friend_request': friendRequests = friendRequests.filter((r) => r.id !== args.id); return null;
    case 'list_targets': return targets;
    case 'target_thumbnail': await new Promise((r) => setTimeout(r, 80)); return thumbs[args.id as string] ?? null;
    case 'list_audio_apps': return apps();
    case 'create_room': roomPassword = String(args.password ?? '') || null; return roomSnap();
    case 'join_room':
      // Pré-visualização do pedido de senha: o código ARCA-SENHA exige a senha 1234.
      if (args.code === 'ARCA-SENHA' && args.password !== '1234') throw new Error(args.password ? 'SENHA_INCORRETA' : 'SENHA_NECESSARIA');
      return roomSnap();
    case 'set_room_password': roomPassword = String(args.password ?? '') || null; return null;
    case 'room_status': return roomSnap();
    case 'start_host': mockHosting = true; return null;
    case 'stop_host': mockHosting = false; activeStreams.delete('preview'); return null;
    case 'subscribe_host_preview': void mockStreamFeed('preview', args); return null;
    case 'stop_host_preview': activeStreams.delete('preview'); return null;
    case 'host_status': return CAMERA_PREVIEW ? { ...host(), ...CAMERA_PREVIEW } : host();
    case 'respond_join': pending = pending.filter((p) => p.id !== args.id); return null;
    case 'viewer_status': return viewer;
    case 'watch': void mockStreamFeed(String(args.code ?? 'watch'), args); return null;
    case 'set_watch_quality': return true;
    case 'stop_watch': if (args.code) activeStreams.delete(String(args.code)); else activeStreams.clear(); return null;
    case 'diagnostics': return `ArcaCast ${info.version} (dados fictícios)\n\n[Interface]\n${String(args.ui ?? '')}`;
    case 'check_update': return location.search.includes('update')
      ? { version: '1.0.1', currentVersion: info.version, notes: 'Correções de rede e da prévia.', date: null }
      : null;
    case 'install_update': {
      const ch = args.onEvent as MockChannel<unknown>;
      for (let i = 1; i <= 10; i++) {
        await new Promise((r) => setTimeout(r, 200));
        ch.onmessage({ kind: 'progress', downloaded: i * 1e6, total: 10e6 });
      }
      ch.onmessage({ kind: 'verifying' });
      await new Promise((r) => setTimeout(r, 600));
      ch.onmessage({ kind: 'installing' });
      return null;
    }
    case 'room_extras': return {
      available: true, capable: [info.id, '1', '2'], marksOff: marksAllowed ? [] : [info.id], myMarksAllowed: marksAllowed, chat: roomChat,
    };
    case 'send_room_chat': {
      const m: RoomChatMsg = { from: info.id, name: info.profile.nick, color: info.profile.color, text: String(args.text).trim(), at: Date.now(), mine: true };
      roomChat = [...roomChat, m];
      mockEmit('room-chat', m);
      return null;
    }
    case 'set_marks_allowed': marksAllowed = Boolean(args.allowed); mockEmit('room-extra', null); return null;
    case 'send_mark': return null;
    case 'recent_marks': return [];
    case 'get_auto_update': return autoUpdate;
    case 'set_auto_update': autoUpdate = Boolean(args.enabled); return null;
    case 'get_close_action': return closeAction;
    case 'set_close_action': closeAction = String(args.action); return null;
    default: return null;
  }
}
