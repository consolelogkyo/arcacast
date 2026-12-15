import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  api, calcStreamParams, resIdForHeight, type AudioApp, type ContentMode, type HostReq, type Policy, type ResId, type Target,
} from '../api';
import { AppIcon, ContentModePicker, Meter, ResolutionPicker } from '../components/bits';
import { Back, Broadcast, Camera, Check, Monitor, Refresh, Window } from '../icons';
import { PasswordField } from '../components/Modals';

type Tab = Target['kind'];

const SourceIcon = ({ t, size }: { t: Target; size: number }) =>
  t.kind === 'window' ? <AppIcon src={t.icon} name={t.appName} size={size} />
    : t.kind === 'camera' ? <Camera width={size} className="dim" />
      : <Monitor width={size} className="dim" />;

type AudioMode = 'apps' | 'exclude' | 'none';

interface Props {
  mode: 'new' | 'edit';
  initial?: HostReq | null;
  commonCodecs?: ('h264' | 'hevc' | 'av1')[];
  inExistingRoom?: boolean;
  onCancel: () => void;
  onSubmit: (req: HostReq) => Promise<void>;
}

const POLICIES: { id: Policy; t: string; d: string }[] = [
  { id: 'contacts', t: 'Contatos entram direto', d: 'Quem não é contato pede para entrar' },
  { id: 'ask', t: 'Todos pedem para entrar', d: 'Você aceita um por um' },
  { id: 'open', t: 'Qualquer um com o código', d: 'Sem aprovação' },
];

export function Setup({ mode, initial, commonCodecs, inExistingRoom, onCancel, onSubmit }: Props) {
  const [targets, setTargets] = useState<Target[]>([]);
  const [thumbs, setThumbs] = useState<Record<string, string | null>>({});
  const [tab, setTab] = useState<Tab>('window');
  const [target, setTarget] = useState<string | null>(initial?.targetId ?? null);
  const [apps, setApps] = useState<AudioApp[]>([]);
  const [selected, setSelected] = useState<Record<number, number>>(
    () => Object.fromEntries((initial?.audio ?? []).map((a) => [a.pid, a.gain])),
  );
  const [audioMode, setAudioMode] = useState<AudioMode>(
    initial ? (initial.excludePid ? 'exclude' : initial.audio.length ? 'apps' : 'none') : 'apps',
  );
  const [excludePid, setExcludePid] = useState<number | null>(initial?.excludePid ?? null);

  const [contentMode, setContentMode] = useState<ContentMode>(
    initial?.contentMode ?? (initial?.fps === 30 ? 'reading' : 'games'),
  );
  const [resId, setResId] = useState<ResId>(() => (initial ? resIdForHeight(initial.height) : '1080p'));
  const initialCalc = calcStreamParams(contentMode, resId);

  const [fps, setFps] = useState<number>(initial?.fps ?? initialCalc.fps);
  const [kbps, setKbps] = useState<number>(initial?.bitrateKbps ?? initialCalc.kbps);
  const [codec, setCodec] = useState<HostReq['codec']>(initial?.codec ?? 'h264');
  const [maxDirect, setMaxDirect] = useState(initial?.maxDirect ?? 4);
  const [policy, setPolicy] = useState<Policy>(initial?.policy ?? 'contacts');
  const [password, setPassword] = useState('');
  const [cursor, setCursor] = useState(initial?.showCursor ?? true);
  const [advanced, setAdvanced] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const autoAudio = useRef(mode === 'new');
  const thumbSeq = useRef(0);

  const loadVisibleThumbs = useCallback(async (list: Target[], activeTab: Tab) => {
    const token = ++thumbSeq.current;
    // Câmeras não têm miniatura: abrir a câmera só para isso acenderia a luz dela.
    const visible = list.filter((t) => t.kind === activeTab && t.kind !== 'camera');
    for (const t of visible) {
      if (token !== thumbSeq.current || document.hidden) return;
      if (t.minimized) {
        setThumbs((m) => (m[t.id] === null ? m : { ...m, [t.id]: null }));
        continue;
      }
      const img = await api.targetThumbnail(t.id).catch(() => null);
      if (token !== thumbSeq.current) return;
      setThumbs((m) => ({ ...m, [t.id]: img }));
    }
  }, []);

  const refresh = useCallback(async () => {
    if (document.hidden) return;
    const list = await api.listTargets().catch(() => [] as Target[]);
    setTargets(list);
    void loadVisibleThumbs(list, tab);
  }, [loadVisibleThumbs, tab]);

  useEffect(() => {
    void refresh();
    const t = setInterval(refresh, 9000);
    return () => { thumbSeq.current++; clearInterval(t); };
  }, [refresh]);

  useEffect(() => {
    let alive = true;
    const tick = () => {
      if (!document.hidden) api.listAudioApps().then((a) => alive && setApps(a)).catch(() => {});
    };
    tick();
    const interval = audioMode === 'apps' ? 400 : 2000;
    const t = setInterval(tick, interval);
    return () => { alive = false; clearInterval(t); };
  }, [audioMode]);

  const chosen = targets.find((t) => t.id === target);
  useEffect(() => {
    if (chosen && chosen.kind !== tab && mode === 'edit') setTab(chosen.kind);
  }, [chosen, tab, mode]);
  const shown = targets.filter((t) => t.kind === tab);
  // Ordem alfabética estável: a lista não pula quando um app começa ou para de tocar.
  const sortedApps = useMemo(
    () => [...apps].sort((a, b) => a.name.localeCompare(b.name, 'pt-BR', { sensitivity: 'base' })),
    [apps],
  );

  const pickTarget = (t: Target) => {
    setTarget(t.id);
    if (t.kind === 'window' && audioMode === 'apps' && autoAudio.current) {
      const app = apps.find((a) => a.pid === t.appRootPid);
      setSelected(app ? { [app.pid]: 1 } : {});
    }
  };

  const discord = useMemo(() => apps.find((a) => /discord/i.test(a.name)), [apps]);
  useEffect(() => { if (excludePid === null && discord) setExcludePid(discord.pid); }, [discord, excludePid]);

  const codecAllowed = (c: HostReq['codec']) => !commonCodecs || commonCodecs.includes(c);

  const handleModeChange = (m: ContentMode) => {
    setContentMode(m);
    const next = calcStreamParams(m, resId);
    setFps(next.fps);
    setKbps(next.kbps);
  };

  const handleResChange = (r: ResId) => {
    setResId(r);
    const next = calcStreamParams(contentMode, r);
    setFps(next.fps);
    setKbps(next.kbps);
  };

  const calc = calcStreamParams(contentMode, resId);
  const audioNames = audioMode === 'apps'
    ? Object.keys(selected).map((pid) => apps.find((a) => a.pid === Number(pid))?.name).filter(Boolean)
    : audioMode === 'exclude' ? ['Áudio do PC'] : [];

  const submit = async () => {
    if (!target) return;
    setBusy(true);
    setError(null);
    try {
      await onSubmit({
        targetId: target,
        audio: audioMode === 'apps' ? Object.entries(selected).map(([pid, gain]) => ({
          pid: Number(pid), name: apps.find((a) => a.pid === Number(pid))?.name
            ?? initial?.audio.find((a) => a.pid === Number(pid))?.name ?? `App ${pid}`, gain,
        })) : [],
        excludePid: audioMode === 'exclude' ? excludePid : null,
        codec: codecAllowed(codec) ? codec : 'h264',
        height: calc.height,
        fps,
        bitrateKbps: kbps,
        showCursor: cursor,
        maxDirect,
        policy,
        contentMode,
        password: inExistingRoom ? null : password.trim() || null,
      });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="setup">
      <div className="page-head">
        <button className="icon-btn" title="Voltar" onClick={onCancel}><Back /></button>
        <h1>{mode === 'new' ? 'Compartilhar tela' : 'Trocar tela ou áudio'}</h1>
        {mode === 'edit' && <><span className="live-badge">AO VIVO</span><span className="dim small">Sua transmissão continua no ar enquanto você escolhe</span></>}
        <div className="summary grow" style={{ justifyContent: 'flex-end', marginLeft: 16 }}>
          {chosen ? <SourceIcon t={chosen} size={16} /> : null}
          <span className="ellipsis" style={{ color: error ? 'var(--danger)' : undefined }}>
            {error ?? (chosen
              ? `${chosen.kind === 'window' ? chosen.appName : chosen.title} · ${chosen.kind === 'camera' ? 'câmera' : calc.resLabel} · ${audioNames.length ? `som: ${audioNames.join(', ')}` : 'sem som'}`
              : 'Escolha uma janela, tela ou câmera')}
          </span>
        </div>
        <button className="btn primary" disabled={!target || busy} onClick={submit}>
          {mode === 'new' ? <><Broadcast /> {busy ? 'Iniciando…' : 'Transmitir agora'}</> : busy ? 'Aplicando…' : 'Aplicar mudanças'}
        </button>
      </div>

      <div className="setup-body">
        <section className="sources">
          <div className="sources-head">
            <div className="seg">
              <button className={tab === 'window' ? 'on' : ''} onClick={() => setTab('window')}>
                Janelas <span className="faint">{targets.filter((t) => t.kind === 'window').length}</span>
              </button>
              <button className={tab === 'monitor' ? 'on' : ''} onClick={() => setTab('monitor')}>
                Telas <span className="faint">{targets.filter((t) => t.kind === 'monitor').length}</span>
              </button>
              <button className={tab === 'camera' ? 'on' : ''} onClick={() => setTab('camera')}>
                Câmera <span className="faint">{targets.filter((t) => t.kind === 'camera').length}</span>
              </button>
            </div>
            <div className="spacer" />
            <button className="icon-btn sm" title="Atualizar miniaturas" onClick={refresh}><Refresh /></button>
          </div>
          <div className="thumb-grid">
            {shown.map((t) => (
              <div key={t.id} className={`thumb-card ${t.id === target ? 'on' : ''}`} onClick={() => pickTarget(t)}>
                <div className="thumb-img">
                  {thumbs[t.id] ? (
                    <img src={thumbs[t.id]!} alt="" draggable={false} />
                  ) : (
                    <div className="ph">
                      {t.icon ? <img src={t.icon} alt="" /> : t.kind === 'monitor' ? <Monitor width={28} /> : t.kind === 'camera' ? <Camera width={30} /> : <Window width={28} />}
                      <span>{t.kind === 'camera' ? 'Webcam · a imagem aparece ao transmitir' : t.minimized ? 'Minimizada' : thumbs[t.id] === null ? 'Sem prévia' : 'Carregando…'}</span>
                    </div>
                  )}
                </div>
                <div className="thumb-meta">
                  <SourceIcon t={t} size={18} />
                  <div className="grow">
                    <div className="t ellipsis" title={t.title}>{t.title}</div>
                    <div className="s ellipsis">{t.kind === 'monitor' ? `${t.width}×${t.height}${t.appName ? ` · ${t.appName}` : ''}` : t.appName}</div>
                  </div>
                </div>
                {t.id === target && <div className="thumb-check"><Check /></div>}
              </div>
            ))}
            {shown.length === 0 && (
              <div className="faint small" style={{ padding: 8 }}>
                {tab === 'camera' ? 'Nenhuma câmera conectada. Conecte uma webcam e clique em atualizar.' : 'Nada encontrado.'}
              </div>
            )}
          </div>
        </section>

        <aside className="settings-panel">
          <div className="settings-scroll">
            <div className="section">
              <div className="section-head"><div className="label">Áudio</div></div>
              <div className="seg full">
                <button className={audioMode === 'apps' ? 'on' : ''} onClick={() => { setAudioMode('apps'); autoAudio.current = false; }}>Escolher apps</button>
                <button className={audioMode === 'exclude' ? 'on' : ''} onClick={() => setAudioMode('exclude')}>Tudo menos…</button>
                <button className={audioMode === 'none' ? 'on' : ''} onClick={() => setAudioMode('none')}>Sem áudio</button>
              </div>
              {audioMode === 'apps' && (
                <div className="faint tiny">Apps abertos aparecem mesmo sem som agora; o áudio deles entra na transmissão quando tocarem.</div>
              )}
              {audioMode === 'apps' && (
                <div className="audio-list">
                  {sortedApps.map((a) => {
                    const on = a.pid in selected;
                    return (
                      <div key={a.pid} className="audio-row" onClick={() => {
                        autoAudio.current = false;
                        setSelected((s) => {
                          const n = { ...s };
                          if (on) delete n[a.pid]; else n[a.pid] = 1;
                          return n;
                        });
                      }}>
                        <div className={`check ${on ? 'on' : ''}`}>{on && <Check />}</div>
                        <AppIcon src={a.icon} name={a.name} />
                        <div className="info">
                          <div className="ellipsis small">{a.name}</div>
                          <Meter peak={a.peak} />
                        </div>
                        {on && (
                          <input className="vol" type="range" min={0} max={150} title="Volume desta fonte"
                            value={Math.round((selected[a.pid] ?? 1) * 100)}
                            onClick={(e) => e.stopPropagation()}
                            onChange={(e) => setSelected((s) => ({ ...s, [a.pid]: Number(e.target.value) / 100 }))} />
                        )}
                      </div>
                    );
                  })}
                  {apps.length === 0 && <div className="audio-empty">Nenhum app aberto encontrado.</div>}
                </div>
              )}
              {audioMode === 'exclude' && (
                <div className="col">
                  <div className="dim small">Envia todo o som do PC, menos este app (ex.: isolar a call do Discord):</div>
                  <select className="input" value={excludePid ?? ''} onChange={(e) => setExcludePid(Number(e.target.value))}>
                    {sortedApps.map((a) => <option key={a.pid} value={a.pid}>{a.name}</option>)}
                  </select>
                </div>
              )}
              {audioMode === 'none' && <div className="dim small">Só a imagem será transmitida.</div>}
            </div>

            <div className="section">
              <div className="section-head"><div className="label">O que você vai transmitir?</div></div>
              <ContentModePicker value={contentMode} onChange={handleModeChange} />
            </div>

            <div className="section">
              <div className="section-head"><div className="label">Qualidade</div></div>
              <ResolutionPicker value={resId} onChange={handleResChange} />
            </div>

            {!inExistingRoom && (
              <div className="section">
                <div className="section-head"><div className="label">Quem pode entrar na sala</div></div>
                <select className="input" value={policy} onChange={(e) => setPolicy(e.target.value as Policy)}>
                  {POLICIES.map((o) => <option key={o.id} value={o.id}>{o.t}</option>)}
                </select>
                <div className="faint tiny">{POLICIES.find((o) => o.id === policy)!.d}.</div>
                <div className="field" style={{ marginTop: 6 }}>
                  <span className="small">Senha da sala (opcional)</span>
                  <PasswordField value={password} onChange={setPassword} />
                  {password.trim() && <div className="faint tiny">Quem digitar a senha certa entra direto.</div>}
                </div>
              </div>
            )}

            <div className="section">
              <div className="option" style={{ margin: '-4px -6px' }} onClick={() => setAdvanced((v) => !v)}>
                <div className={`check ${advanced ? 'on' : ''}`}>{advanced && <Check />}</div>
                <div>
                  <div className="t">Opções avançadas</div>
                  <div className="faint tiny">Ajustar FPS, taxa de bits, codec e vagas diretas</div>
                </div>
              </div>

              {advanced && (
                <div className="col modal-anim" style={{ gap: 13, marginTop: 6 }}>
                  <div className="field">
                    <span className="small">Taxa de quadros</span>
                    <div className="seg full">
                      <button className={fps === 30 ? 'on' : ''} onClick={() => setFps(30)}>30 fps</button>
                      <button className={fps === 60 ? 'on' : ''} onClick={() => setFps(60)}>60 fps</button>
                    </div>
                  </div>
                  <div className="field">
                    <div className="section-head"><span className="small">Bitrate teto (ABR)</span><span className="mono dim small">{(kbps / 1000).toFixed(1)} Mbps</span></div>
                    <input type="range" min={1000} max={20000} step={500} value={kbps} onChange={(e) => setKbps(Number(e.target.value))} />
                  </div>
                  <div className="field">
                    <div className="section-head"><span className="small">Espectadores diretos</span><span className="mono dim small">{maxDirect}</span></div>
                    <input type="range" min={1} max={10} value={maxDirect} onChange={(e) => setMaxDirect(Number(e.target.value))} />
                  </div>
                  <div className="field">
                    <span className="small">Codec</span>
                    <div className="seg full">
                      <button className={codec === 'h264' ? 'on' : ''} onClick={() => setCodec('h264')}>H.264</button>
                      <button className={codec === 'hevc' ? 'on' : ''} disabled={!codecAllowed('hevc')} onClick={() => setCodec('hevc')}>HEVC</button>
                      <button className={codec === 'av1' ? 'on' : ''} disabled={!codecAllowed('av1')} onClick={() => setCodec('av1')}>AV1</button>
                    </div>
                  </div>
                  <div className="option" style={{ margin: '0 -6px' }} onClick={() => setCursor((c) => !c)}>
                    <div className={`check ${cursor ? 'on' : ''}`}>{cursor && <Check />}</div>
                    <div className="t">Mostrar o cursor do mouse</div>
                  </div>
                </div>
              )}
            </div>
          </div>
        </aside>
      </div>
    </div>
  );
}
