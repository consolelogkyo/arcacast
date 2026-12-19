// Tema de Natal TEMPORÁRIO (só na 1.3.0). Para tirar de vez: apague este arquivo, `components/Christmas.tsx`
// e `xmas.css`, e as linhas marcadas com "TEMA DE NATAL" em main.tsx, App.tsx, Hub.tsx e Settings.tsx.
//
// Mesmo sem tirar, o tema some sozinho depois de XMAS_UNTIL (quem continuar na 1.3.0 em janeiro não fica
// com neve na tela) e cada pessoa pode desligar em Ajustes > Aplicativo.

/** Chave geral: `false` desliga o tema inteiro sem apagar nada. */
export const XMAS_ENABLED = true;
/** Primeiro dia e dia seguinte ao último (horário do PC). */
const XMAS_FROM = new Date(2026, 11, 1);
const XMAS_UNTIL = new Date(2027, 0, 7);
const KEY = 'arca.xmas';

/** Estamos na época do tema (independe da escolha da pessoa). */
export const christmasSeason = (now = new Date()) => XMAS_ENABLED && now >= XMAS_FROM && now < XMAS_UNTIL;

/** O tema deve aparecer: época certa e a pessoa não desligou. */
export const christmasOn = () => {
  if (!christmasSeason()) return false;
  try { return localStorage.getItem(KEY) !== '0'; } catch { return true; }
};

/** Liga ou desliga na hora (a abertura natalina vale a partir da próxima vez que o app abrir). */
export const setChristmasOn = (on: boolean) => {
  try { localStorage.setItem(KEY, on ? '1' : '0'); } catch { /* ignore */ }
  document.documentElement.classList.toggle('xmas', christmasOn());
  window.dispatchEvent(new Event('arca-xmas'));
};
