// Ícones de traço 1.5px, desenhados à mão para manter o visual "hardware".
import type { SVGProps } from 'react';

const base = { fill: 'none', stroke: 'currentColor', strokeWidth: 1.5, strokeLinecap: 'round', strokeLinejoin: 'round', viewBox: '0 0 24 24' } as const;
type P = SVGProps<SVGSVGElement>;

export const Logo = (p: P) => (
  <svg viewBox="0 0 512 512" {...p}>
    <path d="M256 104 L400 392 H340 L256 214 L172 392 H112 Z" fill="#E8E9EC" />
    <rect x="176" y="322" width="160" height="34" rx="6" fill="#E8E9EC" />
    <circle cx="398" cy="128" r="40" fill="#FF5500" />
  </svg>
);
export const Monitor = (p: P) => <svg {...base} {...p}><rect x="3" y="4" width="18" height="12" rx="1.5" /><path d="M8 20h8M12 16v4" /></svg>;
export const Window = (p: P) => <svg {...base} {...p}><rect x="3" y="4" width="18" height="16" rx="1.5" /><path d="M3 8.5h18" /></svg>;
export const Broadcast = (p: P) => <svg {...base} {...p}><circle cx="12" cy="12" r="2" /><path d="M8.5 8.5a5 5 0 0 0 0 7M15.5 8.5a5 5 0 0 1 0 7M5.6 5.6a9 9 0 0 0 0 12.8M18.4 5.6a9 9 0 0 1 0 12.8" /></svg>;
export const StopScreen = (p: P) => <svg {...base} {...p}><rect x="3" y="4" width="18" height="13" rx="1.5" /><path d="M8 21h8M9.5 8l5 5M14.5 8l-5 5" /></svg>;
export const Play = (p: P) => <svg {...base} {...p}><path d="M7 5v14l11-7z" /></svg>;
export const Copy = (p: P) => <svg {...base} {...p}><rect x="8" y="8" width="12" height="12" rx="1.5" /><path d="M16 8V5.5A1.5 1.5 0 0 0 14.5 4h-9A1.5 1.5 0 0 0 4 5.5v9A1.5 1.5 0 0 0 5.5 16H8" /></svg>;
export const Plus = (p: P) => <svg {...base} {...p}><path d="M12 5v14M5 12h14" /></svg>;
export const X = (p: P) => <svg {...base} {...p}><path d="M6 6l12 12M18 6L6 18" /></svg>;
export const Check = (p: P) => <svg {...base} strokeWidth={3} {...p}><path d="M5 12.5l4.5 4.5L19 7" /></svg>;
export const Volume = (p: P) => <svg {...base} {...p}><path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z" /><path d="M15.5 9a4 4 0 0 1 0 6M18 6.5a7.5 7.5 0 0 1 0 11" /></svg>;
export const Mute = (p: P) => <svg {...base} {...p}><path d="M4 9.5h3.5L12 5.5v13l-4.5-4H4z" /><path d="M16 9.5l5 5M21 9.5l-5 5" /></svg>;
export const Pip = (p: P) => <svg {...base} {...p}><rect x="3" y="5" width="18" height="14" rx="1.5" /><rect x="12" y="11" width="7" height="6" rx="1" fill="currentColor" stroke="none" /></svg>;
export const Fullscreen = (p: P) => <svg {...base} {...p}><path d="M4 9V5.5A1.5 1.5 0 0 1 5.5 4H9M15 4h3.5A1.5 1.5 0 0 1 20 5.5V9M20 15v3.5a1.5 1.5 0 0 1-1.5 1.5H15M9 20H5.5A1.5 1.5 0 0 1 4 18.5V15" /></svg>;
export const Users = (p: P) => <svg {...base} {...p}><circle cx="9" cy="8.5" r="3.5" /><path d="M2.5 19.5a6.5 6.5 0 0 1 13 0M16 5.2a3.5 3.5 0 0 1 0 6.6M18.5 14a6.5 6.5 0 0 1 3 5.5" /></svg>;
export const Back = (p: P) => <svg {...base} {...p}><path d="M15 5l-7 7 7 7" /></svg>;
export const Chevron = (p: P) => <svg {...base} {...p}><path d="M9 5l7 7-7 7" /></svg>;
export const Trash = (p: P) => <svg {...base} {...p}><path d="M4 7h16M9 7V4.5h6V7M6.5 7l1 13h9l1-13" /></svg>;
export const Speaker = (p: P) => <svg {...base} {...p}><rect x="6" y="3" width="12" height="18" rx="2" /><circle cx="12" cy="14" r="3.5" /><circle cx="12" cy="7" r="1" /></svg>;
export const Refresh = (p: P) => <svg {...base} {...p}><path d="M20 11a8 8 0 0 0-14.6-4.5M4 13a8 8 0 0 0 14.6 4.5" /><path d="M5 3v4h4M19 21v-4h-4" /></svg>;
export const Gear = (p: P) => <svg {...base} {...p}><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.6 1.6 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.6 1.6 0 0 0-1.8-.3 1.6 1.6 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.6 1.6 0 0 0-1-1.5 1.6 1.6 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.6 1.6 0 0 0 .3-1.8 1.6 1.6 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.6 1.6 0 0 0 1.5-1 1.6 1.6 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.6 1.6 0 0 0 1.8.3H9a1.6 1.6 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.6 1.6 0 0 0 1 1.5 1.6 1.6 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.6 1.6 0 0 0-.3 1.8V9a1.6 1.6 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.6 1.6 0 0 0-1.5 1z" /></svg>;
export const Sliders = (p: P) => <svg {...base} {...p}><path d="M4 7h10M18 7h2M4 17h4M12 17h8" /><circle cx="16" cy="7" r="2" /><circle cx="10" cy="17" r="2" /></svg>;
export const Gauge = (p: P) => <svg {...base} {...p}><path d="M4.5 17a8.5 8.5 0 1 1 15 0" /><path d="M12 13l4-5" /><circle cx="12" cy="13" r="1.2" fill="currentColor" /></svg>;
export const Eye = (p: P) => <svg {...base} {...p}><path d="M2.5 12s3.5-6.5 9.5-6.5 9.5 6.5 9.5 6.5-3.5 6.5-9.5 6.5S2.5 12 2.5 12z" /><circle cx="12" cy="12" r="2.8" /></svg>;
export const EyeOff = (p: P) => <svg {...base} {...p}><path d="M3 3l18 18M10.6 10.6a2 2 0 0 0 2.8 2.8" /><path d="M9.9 5.7A9.7 9.7 0 0 1 12 5.5c6 0 9.5 6.5 9.5 6.5a16.8 16.8 0 0 1-3.2 4.1M6.3 6.3C3.9 8 2.5 12 2.5 12s3.5 6.5 9.5 6.5a9.8 9.8 0 0 0 4.3-1" /></svg>;
export const Grid = (p: P) => <svg {...base} {...p}><rect x="3" y="4" width="8" height="16" rx="1.5" /><rect x="13" y="4" width="8" height="16" rx="1.5" /></svg>;
export const LogOut = (p: P) => <svg {...base} {...p}><path d="M9 20H5.5A1.5 1.5 0 0 1 4 18.5v-13A1.5 1.5 0 0 1 5.5 4H9M16 17l5-5-5-5M21 12H9" /></svg>;
export const Camera = (p: P) => <svg {...base} {...p}><path d="M3 8.5A1.5 1.5 0 0 1 4.5 7H7l1.5-2.5h7L17 7h2.5A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z" /><circle cx="12" cy="12.5" r="3.5" /></svg>;
export const PopOut = (p: P) => <svg {...base} {...p}><path d="M14 4h6v6M20 4l-8 8" /><path d="M18 14v4.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10" /></svg>;
export const UserPlus = (p: P) => <svg {...base} {...p}><circle cx="9.5" cy="8.5" r="3.5" /><path d="M3 19.5a6.5 6.5 0 0 1 13 0M19 8v6M16 11h6" /></svg>;
export const Move = (p: P) => <svg {...base} {...p}><path d="M12 3v18M3 12h18M9 6l3-3 3 3M9 18l3 3 3-3M6 9l-3 3 3 3M18 9l3 3-3 3" /></svg>;
export const Lock = (p: P) => <svg {...base} {...p}><rect x="5" y="10.5" width="14" height="10" rx="1.5" /><path d="M8 10.5V7.5a4 4 0 0 1 8 0v3" /></svg>;
export const Sparkle = (p: P) => <svg {...base} {...p}><path d="M12 3.5l1.9 5.1 5.1 1.9-5.1 1.9L12 17.5l-1.9-5.1-5.1-1.9 5.1-1.9z" /><path d="M18.5 15.5l.7 1.8 1.8.7-1.8.7-.7 1.8-.7-1.8-1.8-.7 1.8-.7z" /></svg>;
export const Folder = (p: P) => <svg {...base} {...p}><path d="M3.5 7A1.5 1.5 0 0 1 5 5.5h4l2 2h8A1.5 1.5 0 0 1 20.5 9v8.5A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z" /></svg>;
export const ArrowUp = (p: P) => <svg {...base} strokeWidth={2.2} {...p}><path d="M12 19V5.5M6 11.5l6-6 6 6" /></svg>;
export const Clock = (p: P) => <svg {...base} {...p}><circle cx="12" cy="12" r="8.5" /><path d="M12 7.5V12l3 2" /></svg>;
export const Chat = (p: P) => <svg {...base} {...p}><path d="M4 5.5h16v11H11l-4.5 3.5v-3.5H4z" /></svg>;
export const User = (p: P) => <svg {...base} {...p}><circle cx="12" cy="8.5" r="3.8" /><path d="M4.5 20a7.5 7.5 0 0 1 15 0" /></svg>;
export const Help = (p: P) => <svg {...base} {...p}><circle cx="12" cy="12" r="9" /><path d="M9.5 9.5a2.5 2.5 0 1 1 3.6 2.2c-.8.4-1.1.9-1.1 1.8M12 16.8v.2" /></svg>;
export const Info = (p: P) => <svg {...base} {...p}><circle cx="12" cy="12" r="9" /><path d="M12 11v5.5M12 7.5v.2" /></svg>;
export const Power = (p: P) => <svg {...base} {...p}><path d="M12 3.5v8M7 6.5a8 8 0 1 0 10 0" /></svg>;
export const PencilOff = (p: P) => <svg {...base} {...p}><path d="M15.5 4.5l4 4-3.2 3.2M12.3 7.7L4 16v4h4l8.3-8.3" /><path d="M3 3l18 18" /></svg>;
export const Target = (p: P) => <svg {...base} {...p}><circle cx="12" cy="12" r="7.5" /><circle cx="12" cy="12" r="2.2" fill="currentColor" /><path d="M12 1.8v3M12 19.2v3M1.8 12h3M19.2 12h3" /></svg>;
export const Pencil = (p: P) => <svg {...base} {...p}><path d="M15.5 4.5l4 4L8 20H4v-4L15.5 4.5z" /><path d="M13.5 6.5l4 4" /></svg>;
