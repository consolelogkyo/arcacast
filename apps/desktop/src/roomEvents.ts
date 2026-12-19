// Eventos do chat da sala e dos desenhos. No app vêm do backend (Tauri); na prévia do navegador
// (sem backend) vêm do barramento falso de `mock.ts`.
import { listen } from '@tauri-apps/api/event';
import type { MarkEvent, RoomChatMsg } from './api';
import { isTauri, mockBus } from './mock';

interface RoomEventMap {
  'room-chat': RoomChatMsg;
  'room-mark': MarkEvent;
  /** Mudou quem entende os extras, quem desligou os desenhos ou a sala ficou disponível. */
  'room-extra': null;
  /** Quem transmite desligou os desenhos: apagar o que está na tela. */
  'marks-clear': null;
}

export function onRoomEvent<K extends keyof RoomEventMap>(name: K, cb: (payload: RoomEventMap[K]) => void): () => void {
  if (isTauri) {
    const un = listen<RoomEventMap[K]>(name, (e) => cb(e.payload));
    return () => { void un.then((f) => f()); };
  }
  const h = (e: Event) => cb((e as CustomEvent<RoomEventMap[K]>).detail);
  mockBus.addEventListener(name, h);
  return () => mockBus.removeEventListener(name, h);
}

const KEY_SHOW_MARKS = 'arca.marks.show';
/** A pessoa quer ver desenhos e pings dos outros (Ajustes > Assistir). */
export const marksShown = () => { try { return localStorage.getItem(KEY_SHOW_MARKS) !== '0'; } catch { return true; } };
export const setMarksShown = (on: boolean) => {
  try { localStorage.setItem(KEY_SHOW_MARKS, on ? '1' : '0'); } catch { /* ignore */ }
  window.dispatchEvent(new Event('arca-marks-shown'));
};
