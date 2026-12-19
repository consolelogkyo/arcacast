// Ajustes: categorias à esquerda, opções à direita. Para acrescentar uma opção, use <Row>; para uma
// categoria nova, acrescente em PAGES e no `switch` do fim.
import { marksShown, setMarksShown } from '../roomEvents';
import { christmasOn, christmasSeason, setChristmasOn } from '../seasonal'; // TEMA DE NATAL
import { useEffect, useState, type ReactNode } from 'react';
import {
  api, type AppInfo, type Availability, type CloseAction, type OverlayCfg, type OverlayPos, type OverlayStyle, type Prefs,
} from '../api';
import { sfx } from '../sfx';
import { probeSupportedCodecs } from '../player';
import {
  Broadcast, Eye, Folder, Help, Info, Monitor, Mute, Power, Refresh, Sparkle, User, Volume, X,
} from '../icons';
import { Avatar } from './bits';
import { AVAILABILITY } from './Social';
import { PathHelpText } from './PathHelp';

const PAGES = [
  { id: 'status', label: 'Perfil e status', icon: User },
  { id: 'overlay', label: 'Aviso ao vivo', icon: Broadcast },
  { id: 'watch', label: 'Assistir', icon: Eye },
  { id: 'sounds', label: 'Sons', icon: Volume },
  { id: 'app', label: 'Aplicativo', icon: Monitor },
  { id: 'help', label: 'Ajuda', icon: Help },
  { id: 'about', label: 'Sobre', icon: Info },
] as const;
export type SettingsPage = (typeof PAGES)[number]['id'];

const KEY_QUALITY_NOTICE = 'arca.qnotice';
export const qualityNoticeOn = () => { try { return localStorage.getItem(KEY_QUALITY_NOTICE) !== '0'; } catch { return true; } };

function Group({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="set-group">
      <h3>{title}</h3>
      <div className="set-card">{children}</div>
    </section>
  );
}

function Row({ title, desc, children, stack }: { title: string; desc?: ReactNode; children?: ReactNode; stack?: boolean }) {
  return (
    <div className={`set-row ${stack ? 'stack' : ''}`}>
      <div className="grow">
        <div className="set-title">{title}</div>
        {desc && <div className="set-desc">{desc}</div>}
      </div>
      {children && <div className="set-control">{children}</div>}
    </div>
  );
}

function Switch({ on, onChange, label }: { on: boolean; onChange: (v: boolean) => void; label: string }) {
  return <button type="button" role="switch" aria-checked={on} aria-label={label} className={`switch ${on ? 'on' : ''}`} onClick={() => onChange(!on)} />;
}

const POSITIONS: { id: OverlayPos; label: string }[] = [
  { id: 'top-left', label: 'Em cima, à esquerda' },
  { id: 'top', label: 'Em cima, no meio' },
  { id: 'top-right', label: 'Em cima, à direita' },
  { id: 'bottom-left', label: 'Embaixo, à esquerda' },
  { id: 'bottom', label: 'Embaixo, no meio' },
  { id: 'bottom-right', label: 'Embaixo, à direita' },
];
const STYLES: { id: OverlayStyle; label: string; hint: string }[] = [
  { id: 'auto', label: 'Automático', hint: 'Mostra o texto e encolhe depois' },
  { id: 'full', label: 'Completo', hint: 'Sempre com o texto' },
  { id: 'compact', label: 'Compacto', hint: 'Ponto e número de pessoas' },
  { id: 'dot', label: 'Só o ponto', hint: 'O mais discreto' },
];

export function OverlayPill({ style, text }: { style: OverlayStyle; text?: string }) {
  return (
    <div className={`ov-pill ${style === 'full' || style === 'auto' ? '' : 'compact'} ${style === 'dot' ? 'only-dot' : ''}`}>
      <span className="dot" />
      {style === 'compact' && <span>3</span>}
      {(style === 'full' || style === 'auto') && <><span>AO VIVO</span><span className="msg">{text ?? '3 assistindo'}</span></>}
    </div>
  );
}

function OverlaySettings({ cfg, onChange }: { cfg: OverlayCfg; onChange: (c: OverlayCfg) => void }) {
  const set = (p: Partial<OverlayCfg>) => onChange({ ...cfg, ...p });
  return (
    <>
      <Group title="Aviso de que você está transmitindo">
        <Row title="Mostrar o aviso" desc="Fica sobre a janela ou tela compartilhada. Só você vê: ele não aparece para quem assiste.">
          <Switch on={cfg.enabled} onChange={(enabled) => set({ enabled })} label="Mostrar o aviso" />
        </Row>
        {!cfg.enabled && <Row title="Pedidos para entrar continuam aparecendo" desc="É por ali que você aceita ou recusa alguém sem sair do jogo." />}
      </Group>
      {cfg.enabled && (
        <>
          <Group title="Posição">
            <div className="ov-stage">
              <div className="ov-screen">
                {POSITIONS.map((p) => (
                  <button key={p.id} type="button" title={p.label} aria-label={p.label} aria-pressed={cfg.position === p.id}
                    className={`ov-spot ${p.id} ${cfg.position === p.id ? 'on' : ''}`} onClick={() => set({ position: p.id })}>
                    {cfg.position === p.id && <span style={{ opacity: cfg.opacity / 100 }}><OverlayPill style={cfg.style} /></span>}
                  </button>
                ))}
              </div>
              <div className="dim small">{POSITIONS.find((p) => p.id === cfg.position)!.label}. Clique em outro ponto da tela para mudar.</div>
            </div>
          </Group>
          <Group title="Aparência">
            <div className="set-cards">
              {STYLES.map((s) => (
                <button key={s.id} type="button" className={`tile mode-tile ${cfg.style === s.id ? 'on' : ''}`} onClick={() => set({ style: s.id })}>
                  <div className="a">{s.label}</div><div className="b">{s.hint}</div>
                </button>
              ))}
            </div>
            <Row title="Transparência" desc={cfg.opacity === 100 ? 'Sem transparência' : `Aviso a ${cfg.opacity}%`}>
              <input style={{ width: 160 }} type="range" min={30} max={100} step={5} value={cfg.opacity} onChange={(e) => set({ opacity: Number(e.target.value) })} />
            </Row>
            <Row title="Mostrar quem entrou e saiu" desc="O nome da pessoa aparece no aviso por alguns segundos.">
              <Switch on={cfg.notifyPeople} onChange={(notifyPeople) => set({ notifyPeople })} label="Mostrar quem entrou e saiu" />
            </Row>
          </Group>
        </>
      )}
    </>
  );
}

export function Settings({
  info, page: initialPage, prefs, onPrefs, onAvailability, autoUpdate, onAutoUpdate, onCheckUpdate, onShowNotes, onClose,
}: {
  info: AppInfo;
  page?: SettingsPage;
  prefs: Prefs;
  onPrefs: (p: Prefs) => void;
  onAvailability: (a: Availability) => void;
  autoUpdate: boolean;
  onAutoUpdate: (v: boolean) => void;
  onCheckUpdate: () => Promise<void>;
  onShowNotes: () => void;
  onClose: () => void;
}) {
  const [page, setPage] = useState<SettingsPage>(initialPage ?? 'status');
  const [checking, setChecking] = useState(false);
  const [diag, setDiag] = useState<'idle' | 'busy' | 'copied' | 'error'>('idle');
  const [closeAction, setCloseAction] = useState<CloseAction | null>(null);
  const [soundOn, setSoundOn] = useState(() => sfx.isEnabled());
  const [soundVol, setSoundVol] = useState(() => sfx.getVolume());
  const [qNotice, setQNotice] = useState(qualityNoticeOn);
  const [showMarks, setShowMarks] = useState(marksShown);
  const [xmasOn, setXmasOn] = useState(christmasOn); // TEMA DE NATAL

  useEffect(() => { api.getCloseAction().then(setCloseAction).catch(() => setCloseAction('ask')); }, []);
  useEffect(() => {
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose(); };
    window.addEventListener('keydown', key);
    return () => window.removeEventListener('keydown', key);
  }, [onClose]);

  const copyDiagnostics = async () => {
    setDiag('busy');
    try {
      const ui = [
        `Decodificação no WebView: ${(await probeSupportedCodecs()).join(', ')}`,
        `Navegador: ${navigator.userAgent}`,
      ].join('\n');
      await navigator.clipboard.writeText(await api.diagnostics(ui));
      setDiag('copied');
    } catch {
      setDiag('error');
    }
    window.setTimeout(() => setDiag('idle'), 3000);
  };

  const body = () => {
    switch (page) {
      case 'status': return (
        <>
          <div className="set-profile">
            <Avatar nick={info.profile.nick} color={info.profile.color} size={48} />
            <div className="grow">
              <div style={{ fontSize: 16, fontWeight: 600 }}>{info.profile.nick}</div>
              <div className="dim small">Apelido, cor e ícone mudam na tela inicial, clicando na sua foto.</div>
            </div>
          </div>
          <Group title="Seu status">
            <div role="radiogroup" aria-label="Seu status">
              {AVAILABILITY.map((a) => (
                <button key={a.id} type="button" role="radio" aria-checked={prefs.availability === a.id} className="set-row pick" onClick={() => onAvailability(a.id)}>
                  <span className={`dot ${a.id}`} />
                  <div className="grow"><div className="set-title">{a.label}</div><div className="set-desc">{a.hint}</div></div>
                  <div className={`radio ${prefs.availability === a.id ? 'on' : ''}`} />
                </button>
              ))}
            </div>
          </Group>
          <Group title="Ausente automático">
            <Row title="Ficar ausente sozinho" desc="Quando você não mexe no teclado nem no mouse. Dentro de uma sala isso não acontece.">
              <select className="input" style={{ width: 150 }} value={prefs.autoAwayMin}
                onChange={(e) => { const n = Number(e.target.value); onPrefs({ ...prefs, autoAwayMin: n }); void api.setAutoAway(n); }}>
                <option value={5}>Após 5 minutos</option>
                <option value={10}>Após 10 minutos</option>
                <option value={30}>Após 30 minutos</option>
                <option value={60}>Após 1 hora</option>
                <option value={0}>Nunca</option>
              </select>
            </Row>
          </Group>
        </>
      );
      case 'overlay': return (
        <OverlaySettings cfg={prefs.overlay} onChange={(overlay) => { onPrefs({ ...prefs, overlay }); void api.setOverlay(overlay); }} />
      );
      case 'watch': return (
        <>
          <Group title="Enquanto você assiste">
            <Row title="Avisar quando a qualidade mudar" desc="Um aviso curto, que some sozinho, quando sua internet oscila e a imagem passa para 720p ou 480p.">
              <Switch on={qNotice} label="Avisar quando a qualidade mudar"
                onChange={(v) => { setQNotice(v); try { localStorage.setItem(KEY_QUALITY_NOTICE, v ? '1' : '0'); } catch { /* ignore */ } }} />
            </Row>
            <Row title="Mostrar desenhos e pings" desc="Rabiscos e pings que as pessoas da sala fazem por cima das telas. Somem sozinhos em poucos segundos. Desligado, você não vê nem faz desenhos.">
              <Switch on={showMarks} label="Mostrar desenhos e pings" onChange={(v) => { setShowMarks(v); setMarksShown(v); }} />
            </Row>
            <Row title="Imagem lisa em primeiro lugar" desc="Se a internet oscila, o ArcaCast atrasa a imagem em uma fração de segundo ou baixa a qualidade só para você, para ela não travar. Volta ao normal sozinho." />
          </Group>
          <Group title="Quando aparece “sem caminho direto”">
            <div className="set-text"><PathHelpText name="quem transmite" /></div>
          </Group>
        </>
      );
      case 'sounds': return (
        <Group title="Sons do aplicativo">
          <Row title="Tocar sons" desc="Entradas e saídas da sala, transmissões, pedidos, mensagens e erros.">
            <Switch on={soundOn} label="Tocar sons" onChange={(v) => { setSoundOn(v); sfx.setEnabled(v); }} />
          </Row>
          <Row title="Volume" desc={soundOn ? `${Math.round(soundVol * 100)}%` : 'Desligado'}>
            {soundOn ? <Volume width={16} className="dim" /> : <Mute width={16} className="dim" />}
            <input style={{ width: 160 }} type="range" min={0} max={120} disabled={!soundOn} value={Math.round(soundVol * 100)}
              onChange={(e) => { const v = Number(e.target.value) / 100; setSoundVol(v); sfx.setVolume(v); }} />
            <button className="btn sm" disabled={!soundOn} onClick={() => sfx.roomJoin()}>Testar</button>
          </Row>
        </Group>
      );
      case 'app': return (
        <>
          {christmasSeason() && ( /* TEMA DE NATAL */
            <Group title="Natal">
              <Row title="Tema de Natal" desc="Neve, luzinhas, gorros e abertura natalina. Fica até 6 de janeiro.">
                <Switch on={xmasOn} label="Tema de Natal" onChange={(v) => { setXmasOn(v); setChristmasOn(v); }} />
              </Row>
            </Group>
          )}
          <Group title="Ao clicar em fechar (×)">
            <div role="radiogroup" aria-label="Ao clicar em fechar">
              {([
                ['ask', 'Perguntar sempre', 'Você escolhe na hora'],
                ['tray', 'Deixar nos ícones ocultos', 'Seus amigos continuam vendo você e a transmissão não para'],
                ['quit', 'Fechar tudo', 'Encerra o ArcaCast e desconecta'],
              ] as [CloseAction, string, string][]).map(([id, t, d]) => (
                <button key={id} type="button" role="radio" aria-checked={closeAction === id} className="set-row pick"
                  onClick={() => { setCloseAction(id); void api.setCloseAction(id); }}>
                  <div className="grow"><div className="set-title">{t}</div><div className="set-desc">{d}</div></div>
                  <div className={`radio ${closeAction === id ? 'on' : ''}`} />
                </button>
              ))}
            </div>
          </Group>
          <Group title="Atualizações">
            <Row title="Atualizar sozinho" desc="Nunca no meio de uma sala. Desligado, o ArcaCast só avisa que há versão nova.">
              <Switch on={autoUpdate} label="Atualizar sozinho" onChange={onAutoUpdate} />
            </Row>
            <Row title={`Versão ${info.version}`} desc="As versões vêm do GitHub oficial e só são instaladas se a assinatura digital e o SHA-256 conferirem.">
              <button className="btn sm" disabled={checking} onClick={async () => { setChecking(true); await onCheckUpdate(); setChecking(false); }}>
                <Refresh /> {checking ? 'Procurando…' : 'Procurar agora'}
              </button>
            </Row>
          </Group>
          <Group title="Encerrar">
            <Row title="Encerrar o ArcaCast agora" desc="Fecha tudo, inclusive o ícone oculto.">
              <button className="btn sm danger" onClick={() => void api.quit()}><Power /> Encerrar</button>
            </Row>
          </Group>
        </>
      );
      case 'help': return (
        <Group title="Algo não funcionou?">
          <Row title="Copiar diagnóstico" desc="Versão, placa de vídeo, driver e o registro recente, para colar no Discord. Não inclui seu código, mensagens, títulos de janelas nem o que aparece na sua tela.">
            <button className="btn sm light" disabled={diag === 'busy'} onClick={() => void copyDiagnostics()}>
              {diag === 'copied' ? 'Copiado!' : diag === 'error' ? 'Não consegui copiar' : diag === 'busy' ? 'Gerando…' : 'Copiar'}
            </button>
          </Row>
          <Row title="Pasta de registros" desc={<span className="mono tiny">%APPDATA%\ArcaCast\logs</span>}>
            <button className="btn sm" onClick={() => void api.openLogs()}><Folder /> Abrir</button>
          </Row>
        </Group>
      );
      case 'about': return (
        <>
          <Group title={`ArcaCast ${info.version}`}>
            <Row title="Direto de um PC para o outro" desc="Sem conta, sem servidor e sem custo. Sua identidade é uma chave que só existe neste computador." />
            <Row title="Novidades" desc="O que mudou em cada versão.">
              <button className="btn sm" onClick={onShowNotes}><Sparkle /> Ver</button>
            </Row>
            <Row stack title="Seu identificador"><div className="mono faint tiny" style={{ wordBreak: 'break-all', userSelect: 'text' }}>{info.id}</div></Row>
          </Group>
        </>
      );
    }
  };

  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="panel settings-modal modal-anim" role="dialog" aria-label="Ajustes">
        <nav className="settings-nav">
          <h2>Ajustes</h2>
          {PAGES.map((p) => (
            <button key={p.id} type="button" className={page === p.id ? 'on' : ''} aria-current={page === p.id ? 'page' : undefined} onClick={() => setPage(p.id)}>
              <p.icon /> <span>{p.label}</span>
            </button>
          ))}
        </nav>
        <div className="settings-page">
          <div className="settings-page-head">
            <h2>{PAGES.find((p) => p.id === page)!.label}</h2>
            <button className="icon-btn" title="Fechar" onClick={onClose}><X /></button>
          </div>
          <div className="settings-page-body" key={page}>{body()}</div>
        </div>
      </div>
    </div>
  );
}
