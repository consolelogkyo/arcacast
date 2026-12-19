import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { getCurrentWindow } from '@tauri-apps/api/window';
import '@fontsource-variable/inter';
import '@fontsource/jetbrains-mono/400.css';
import '@fontsource/jetbrains-mono/600.css';
import './styles.css';
import './xmas.css'; // TEMA DE NATAL (temporário, só na 1.3.0)
import App from './App';
import { Overlay } from './views/Overlay';
import { PipWindow } from './views/PipWindow';
import { MarksOverlay } from './views/MarksOverlay';
import { isTauri } from './mock';
import { api } from './api';
import { christmasOn } from './seasonal'; // TEMA DE NATAL
import { installChristmasSounds } from './xmasSfx'; // TEMA DE NATAL

// Menu de contexto nativo do WebView não combina com o app.
window.addEventListener('contextmenu', (e) => {
  if (!(e.target instanceof HTMLInputElement)) e.preventDefault();
});

window.addEventListener('error', (e) => { void api.logUi('error', `interface: ${e.message} @ ${e.filename}:${e.lineno}`).catch(() => {}); });
window.addEventListener('unhandledrejection', (e) => { void api.logUi('warn', `interface (promise): ${String(e.reason)}`).catch(() => {}); });

// A mesma página serve a janela principal e o indicador "ao vivo" sobre a janela transmitida.
const isOverlay = (isTauri && getCurrentWindow().label === 'overlay') || location.hash.startsWith('#overlay');
// Desenhos e pings da sala sobre a tela de quem transmite.
const isMarks = (isTauri && getCurrentWindow().label === 'marks') || location.hash.startsWith('#marks');
// Janelas separadas de transmissão (PiP por tela): rótulo 'pip-…' e dados no hash.
const isPip = (isTauri && getCurrentWindow().label.startsWith('pip-')) || location.hash.startsWith('#pip');

// TEMA DE NATAL: enfeites na janela principal e no PiP (nunca nas janelas transparentes sobre a tela).
if (!isOverlay && !isMarks && christmasOn()) document.documentElement.classList.add('xmas');
if (!isOverlay && !isMarks) installChristmasSounds();

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    {isOverlay ? <Overlay /> : isMarks ? <MarksOverlay /> : isPip ? <PipWindow /> : <App />}
  </StrictMode>,
);
