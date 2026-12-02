//! Transporte de mídia sobre iroh/QUIC, com árvore de redistribuição anti-CGNAT,
//! proteção contra Keyframe Storm, entrega sem Head-of-Line blocking e troca de camada sem reconexão.
//!
//! Regras críticas de rede:
//! - Relays públicos da n0 nunca transportam vídeo sustentado: se após a janela de hole punching (3 s)
//!   a conexão continuar em relay, tentamos redirecionar o espectador para outro par da sala como ponte P2P;
//!   enquanto não houver caminho direto, o envio de vídeo fica pausado para não congestionar o relay público.
//! - Capacidade real de `relay_slots` desconta os filhos já ativos na subárvore de cada repassador.
//! - Pedidos de keyframe têm cooldown mínimo (1,2 s) para que 1 espectador instável não prejudique a sala.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use arca_proto::{
    clamp_layer, layer_index, AudioHeader, Codec, Control, Member, VideoHeader, ALPN_MEDIA, LAYER_COUNT, LAYER_MEDIUM,
    LAYER_ORIGINAL, MAX_CONTROL, PROTOCOL_VERSION,
};
use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointId};
use tokio::sync::{mpsc, oneshot, Semaphore};

use crate::path_rtt_ms;

/// Maior access unit aceito (um keyframe 4K de alta qualidade cabe folgado).
const MAX_FRAME: usize = 8 * 1024 * 1024;
/// Quadros de vídeo em fila por espectador antes de descartar até o próximo keyframe.
const VIEWER_QUEUE: usize = 8;
/// Quanto tempo um pedido de entrada espera o host decidir.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);
/// Intervalo mínimo entre keyframes solicitados pela rede (evita Keyframe Storm).
const KEYFRAME_COOLDOWN: Duration = Duration::from_millis(1200);
/// Janela inicial tolerada enquanto o hole punching promove o caminho UDP direto.
const HOLEPUNCH_GRACE: Duration = Duration::from_millis(3200);
/// Prazo máximo de envio de um único quadro de vídeo antes de abortar o stream QUIC (`reset`).
const FRAME_SEND_DEADLINE: Duration = Duration::from_millis(450);

pub async fn read_control(recv: &mut RecvStream) -> Result<Control> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_CONTROL {
        bail!("mensagem de controle grande demais ({len})");
    }
    let mut body = vec![0u8; len];
    recv.read_exact(&mut body).await?;
    Control::decode(&body)
}

async fn write_control(send: &mut SendStream, msg: &Control) -> Result<()> {
    send.write_all(&msg.encode()?).await?;
    Ok(())
}

fn close_reason(e: iroh::endpoint::ConnectionError) -> String {
    match e {
        iroh::endpoint::ConnectionError::ApplicationClosed(c) => String::from_utf8_lossy(&c.reason).to_string(),
        other => other.to_string(),
    }
}

/// Conexão de mídia pré-lida até o `Control::Hello`, permitindo rotear pelo `origin` (múltiplos relays no mesmo nó).
pub struct IncomingMedia {
    pub conn: Connection,
    pub send: SendStream,
    pub recv: RecvStream,
    pub origin: EndpointId,
    pub hello: Control,
}

pub async fn accept_hello(conn: Connection) -> Result<IncomingMedia> {
    let (send, mut recv) = conn.accept_bi().await.context("stream de controle")?;
    let hello = read_control(&mut recv).await?;
    let Control::Hello { version, origin, .. } = &hello else {
        bail!("esperava Hello, veio {hello:?}");
    };
    if *version != PROTOCOL_VERSION {
        conn.close(3u32.into(), b"versao incompativel - atualize o ArcaCast");
        bail!("versão de protocolo incompatível: {version}");
    }
    let origin = EndpointId::from_bytes(origin).context("origin inválido")?;
    Ok(IncomingMedia { conn, send, recv, origin, hello })
}

/// Pacote de vídeo pronto para enviar (cabeçalho + dados), compartilhado entre espectadores (`Bytes` = refcount barato).
#[derive(Clone)]
pub struct VideoPacket {
    pub header: VideoHeader,
    pub wire: Bytes,
}

impl VideoPacket {
    pub fn new(header: VideoHeader, data: &[u8]) -> Self {
        let mut v = Vec::with_capacity(VideoHeader::LEN + data.len());
        header.write(&mut v);
        v.extend_from_slice(data);
        Self { header, wire: Bytes::from(v) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinPolicy {
    /// Qualquer um com o código entra.
    Open,
    /// Contatos (e membros da mesma sala) entram direto; os demais pedem permissão.
    ContactsOrAsk,
    /// Todo mundo fora da sala pede permissão.
    AskAll,
}

impl JoinPolicy {
    fn to_u8(self) -> u8 {
        match self {
            JoinPolicy::Open => 0,
            JoinPolicy::ContactsOrAsk => 1,
            JoinPolicy::AskAll => 2,
        }
    }
    fn from_u8(v: u8) -> Self {
        match v {
            0 => JoinPolicy::Open,
            2 => JoinPolicy::AskAll,
            _ => JoinPolicy::ContactsOrAsk,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ViewerStats {
    pub id: Option<EndpointId>,
    pub name: String,
    pub direct: bool,
    pub relay_blocked: bool,
    pub rtt_ms: f64,
    pub received_kbps: u32,
    pub dropped_frames: u64,
    pub late_frames: u32,
    pub audio_lost: u32,
    pub relay_slots: u8,
    pub free_relay_slots: u8,
    pub layer: u8,
    /// Camada atual foi imposta pelo ABR (rebaixado para 720p ou 480p automaticamente).
    pub auto_layer: bool,
    /// Espectador trocou de camada manualmente há pouco: o ABR não deve rebaixá-lo de novo agora.
    pub manual_hold: bool,
}

#[derive(Debug, Clone)]
pub struct JoinRequest {
    pub id: EndpointId,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone)]
pub enum HostEvent {
    ViewerJoined { id: EndpointId, name: String },
    ViewerLeft { id: EndpointId, name: String },
    Redirected { id: EndpointId, name: String },
    JoinRequest(JoinRequest),
    JoinResolved { id: EndpointId },
    /// Um espectador entrou sem suporte ao codec atual; o motor deve cair para `fallback` (ex.: H.264).
    CodecUnsupported { viewer_name: String, fallback: Codec },
}

struct ViewerSlot {
    id: EndpointId,
    conn: Connection,
    connected_at: Instant,
    name: String,
    color: String,
    decoders: Vec<Codec>,
    relay_slots: u8,
    layer: AtomicU8,
    video_tx: mpsc::Sender<VideoPacket>,
    /// Descartando até o próximo keyframe (fila encheu ou acabou de trocar de camada).
    resync: AtomicBool,
    /// O `resync` atual veio de perda (fila cheia ou pedido de keyframe do espectador). Só aí os quadros
    /// pulados contam em `dropped`. Ao entrar ou trocar de camada também se pula até o keyframe, mas isso
    /// não é rede ruim: contar fazia o ABR rebaixar quem acabou de entrar ou de subir de camada 2 s depois.
    resync_loss: AtomicBool,
    stats: Mutex<ViewerStats>,
    dropped: AtomicU64,
    /// Quem está abaixo dele na árvore (informado por ele).
    subtree: Mutex<Vec<Member>>,
    /// Camada atual foi imposta pelo ABR do host.
    auto_layer: AtomicBool,
    /// Aviso `LayerChanged` pendente para o `viewer_control` enviar (255 = nenhum).
    layer_notice: AtomicU8,
    /// Última troca manual (`SetLayer`) feita pelo próprio espectador.
    manual_at: Mutex<Option<Instant>>,
}

/// Quadros sem keyframe de uma camada que ainda não começou (em `EARLY_MAX_AGE`) até o espectador
/// concluir que o keyframe se perdeu e pedir outro.
const STRAY_MAX: usize = 30;
const EARLY_MAX_AGE: Duration = Duration::from_secs(1);

/// Depois de o espectador escolher a qualidade na mão, o ABR respeita a escolha por este tempo.
const MANUAL_LAYER_HOLD: Duration = Duration::from_secs(90);
const NO_NOTICE: u8 = 255;

impl ViewerSlot {
    fn free_slots(&self) -> u8 {
        let my_bytes = *self.id.as_bytes();
        let direct_children = self
            .subtree
            .lock()
            .unwrap()
            .iter()
            .filter(|m| m.via == Some(my_bytes))
            .count();
        (self.relay_slots as usize).saturating_sub(direct_children) as u8
    }

    fn is_relay_blocked(&self) -> bool {
        !crate::is_direct(&self.conn) && self.connected_at.elapsed() >= HOLEPUNCH_GRACE
    }
}

struct HostInner {
    self_id: EndpointId,
    /// Origem da transmissão (aplica política) ou repassador (obedece o Roster de cima).
    root: bool,
    viewers: Mutex<HashMap<EndpointId, Arc<ViewerSlot>>>,
    max_direct: AtomicUsize,
    max_economy: AtomicUsize,
    info: Mutex<[Option<Control>; LAYER_COUNT]>,
    keyframe_needed: [AtomicBool; LAYER_COUNT],
    keyframe_force: [AtomicBool; LAYER_COUNT],
    last_keyframe: Mutex<[Option<Instant>; LAYER_COUNT]>,
    /// A camada 720p só existe quando a original é maior que 720p (o motor avisa). Sem ela, quem pede
    /// 720p recebe a original, que já é 720p ou menos.
    medium_available: AtomicBool,
    events: mpsc::UnboundedSender<HostEvent>,
    policy: AtomicU8,
    contacts: Mutex<HashSet<EndpointId>>,
    /// Membros da sala compartilhada (autorizados automaticamente sem novo prompt).
    room_members: Mutex<HashSet<EndpointId>>,
    room_only: AtomicBool,
    approved: Mutex<HashSet<EndpointId>>,
    banned: Mutex<HashSet<EndpointId>>,
    pending: Mutex<HashMap<EndpointId, (JoinRequest, oneshot::Sender<bool>)>>,
    upstream_roster: Mutex<Option<Control>>,
}

/// Lado que transmite (ou repassa) mídia.
#[derive(Clone)]
pub struct MediaHost {
    inner: Arc<HostInner>,
}

impl MediaHost {
    pub fn new(self_id: EndpointId, root: bool) -> (Self, mpsc::UnboundedReceiver<HostEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let inner = Arc::new(HostInner {
            self_id,
            root,
            viewers: Mutex::new(HashMap::new()),
            max_direct: AtomicUsize::new(usize::MAX),
            max_economy: AtomicUsize::new(12),
            info: Mutex::new([const { None }; LAYER_COUNT]),
            keyframe_needed: [const { AtomicBool::new(true) }; LAYER_COUNT],
            keyframe_force: [const { AtomicBool::new(true) }; LAYER_COUNT],
            last_keyframe: Mutex::new([None; LAYER_COUNT]),
            medium_available: AtomicBool::new(false),
            events: tx,
            policy: AtomicU8::new(JoinPolicy::ContactsOrAsk.to_u8()),
            contacts: Mutex::new(HashSet::new()),
            room_members: Mutex::new(HashSet::new()),
            room_only: AtomicBool::new(false),
            approved: Mutex::new(HashSet::new()),
            banned: Mutex::new(HashSet::new()),
            pending: Mutex::new(HashMap::new()),
            upstream_roster: Mutex::new(None),
        });
        (Self { inner }, rx)
    }

    // ----- configuração -----

    pub fn set_info(&self, layer: u8, info: Control) {
        let idx = layer_index(layer);
        if let (true, Control::StreamInfo { video: Some(v), .. }) = (idx == 0 && self.inner.root, &info) {
            self.check_codec_support(v.codec);
        }
        self.inner.info.lock().unwrap()[idx] = Some(info);
        self.request_keyframe_immediate(idx as u8);
    }

    fn check_codec_support(&self, current: Codec) {
        if current == Codec::H264 {
            return;
        }
        let unsupported = self
            .inner
            .viewers
            .lock()
            .unwrap()
            .values()
            .find(|v| !v.decoders.contains(&current))
            .map(|v| v.name.clone());
        if let Some(viewer_name) = unsupported {
            let _ = self.inner.events.send(HostEvent::CodecUnsupported { viewer_name, fallback: Codec::H264 });
        }
    }

    pub fn request_keyframe_immediate(&self, layer: u8) {
        let idx = layer_index(layer);
        self.inner.keyframe_force[idx].store(true, Ordering::Release);
        self.inner.keyframe_needed[idx].store(true, Ordering::Release);
    }

    pub fn set_max_direct(&self, n: usize) {
        self.inner.max_direct.store(n.max(1), Ordering::Relaxed);
    }

    pub fn max_direct(&self) -> usize {
        self.inner.max_direct.load(Ordering::Relaxed)
    }

    /// Sala com senha: a transmissão só aceita quem passou pela sala (membros ou já aprovados).
    /// Sem isso, quem tivesse o código de quem transmite assistiria sem digitar a senha.
    pub fn set_room_only(&self, on: bool) {
        self.inner.room_only.store(on, Ordering::Relaxed);
    }

    pub fn set_policy(&self, p: JoinPolicy) {
        self.inner.policy.store(p.to_u8(), Ordering::Relaxed);
    }

    pub fn policy(&self) -> JoinPolicy {
        JoinPolicy::from_u8(self.inner.policy.load(Ordering::Relaxed))
    }

    pub fn set_contacts(&self, ids: impl IntoIterator<Item = EndpointId>) {
        *self.inner.contacts.lock().unwrap() = ids.into_iter().collect();
    }

    pub fn set_room_members(&self, ids: impl IntoIterator<Item = EndpointId>) {
        *self.inner.room_members.lock().unwrap() = ids.into_iter().collect();
    }

    pub fn reset_session(&self) {
        self.inner.approved.lock().unwrap().clear();
        self.inner.banned.lock().unwrap().clear();
        self.inner.pending.lock().unwrap().clear();
        *self.inner.info.lock().unwrap() = [const { None }; LAYER_COUNT];
        *self.inner.upstream_roster.lock().unwrap() = None;
        *self.inner.last_keyframe.lock().unwrap() = [None; LAYER_COUNT];
    }

    // ----- sala -----

    pub fn respond(&self, id: EndpointId, accept: bool) {
        if let Some((_, tx)) = self.inner.pending.lock().unwrap().remove(&id) {
            let _ = tx.send(accept);
        }
        let _ = self.inner.events.send(HostEvent::JoinResolved { id });
    }

    pub fn pending_requests(&self) -> Vec<JoinRequest> {
        self.inner.pending.lock().unwrap().values().map(|(r, _)| r.clone()).collect()
    }

    pub fn kick(&self, id: EndpointId) {
        self.inner.banned.lock().unwrap().insert(id);
        self.inner.approved.lock().unwrap().remove(&id);
        if let Some(v) = self.inner.viewers.lock().unwrap().get(&id) {
            v.conn.close(8u32.into(), b"removido pelo host");
        }
    }

    fn slot_member(&self, v: &ViewerSlot) -> Member {
        Member {
            id: *v.id.as_bytes(),
            name: v.name.clone(),
            color: v.color.clone(),
            via: if self.inner.root { None } else { Some(*self.inner.self_id.as_bytes()) },
            layer: v.layer.load(Ordering::Relaxed),
            direct_path: crate::is_direct(&v.conn),
            rtt_ms: path_rtt_ms(&v.conn) as u16,
        }
    }

    pub fn subtree(&self) -> Vec<Member> {
        let viewers: Vec<_> = self.inner.viewers.lock().unwrap().values().cloned().collect();
        let mut out = Vec::new();
        for v in viewers {
            out.push(self.slot_member(&v));
            out.extend(v.subtree.lock().unwrap().iter().cloned());
        }
        out
    }

    pub fn members(&self) -> Vec<Member> {
        if self.inner.root {
            return self.subtree();
        }
        match &*self.inner.upstream_roster.lock().unwrap() {
            Some(Control::Roster { members, .. }) => members.clone(),
            _ => Vec::new(),
        }
    }

    fn roster(&self) -> Option<Control> {
        if !self.inner.root {
            return self.inner.upstream_roster.lock().unwrap().clone();
        }
        let mut allowed: HashSet<[u8; 32]> = self.inner.approved.lock().unwrap().iter().map(|i| *i.as_bytes()).collect();
        for id in self.inner.room_members.lock().unwrap().iter() {
            allowed.insert(*id.as_bytes());
        }
        Some(Control::Roster {
            members: self.subtree(),
            open: self.policy() == JoinPolicy::Open && !self.inner.room_only.load(Ordering::Relaxed),
            allowed: allowed.into_iter().collect(),
            banned: self.inner.banned.lock().unwrap().iter().map(|i| *i.as_bytes()).collect(),
        })
    }

    pub fn set_upstream_roster(&self, roster: Control) {
        if let Control::Roster { banned, .. } = &roster {
            for v in self.inner.viewers.lock().unwrap().values() {
                if banned.contains(v.id.as_bytes()) {
                    v.conn.close(8u32.into(), b"removido pelo host");
                }
            }
        }
        *self.inner.upstream_roster.lock().unwrap() = Some(roster);
    }

    fn relay_authorized(&self, id: &EndpointId) -> Option<bool> {
        match &*self.inner.upstream_roster.lock().unwrap() {
            Some(Control::Roster { open, allowed, banned, .. }) => {
                let b = id.as_bytes();
                Some(!banned.contains(b) && (*open || allowed.contains(b)))
            }
            _ => None,
        }
    }

    /// Lista candidatos disponíveis para repasse (ordenados por conexão direta, vagas livres e menor RTT).
    fn bridge_candidates(&self, exclude: EndpointId) -> Vec<[u8; 32]> {
        let viewers = self.inner.viewers.lock().unwrap();
        let mut c: Vec<_> = viewers
            .values()
            .filter(|v| v.id != exclude && v.layer.load(Ordering::Relaxed) == LAYER_ORIGINAL && crate::is_direct(&v.conn))
            .filter_map(|v| {
                let free = v.free_slots();
                (free > 0).then(|| (v.id, free, path_rtt_ms(&v.conn) as u32))
            })
            .collect();
        c.sort_by_key(|(_, free, rtt)| (std::cmp::Reverse(*free), *rtt));
        c.into_iter().map(|(vid, _, _)| *vid.as_bytes()).collect()
    }

    // ----- estado -----

    /// Devolve `true` se o encoder deve emitir um keyframe agora (respeitando cooldown anti-Keyframe Storm).
    pub fn take_keyframe_request(&self, layer: u8) -> bool {
        let idx = layer_index(layer);
        if !self.inner.keyframe_needed[idx].load(Ordering::Acquire) {
            return false;
        }
        let forced = self.inner.keyframe_force[idx].swap(false, Ordering::AcqRel);
        let mut last = self.inner.last_keyframe.lock().unwrap();
        let now = Instant::now();
        if !forced {
            if let Some(prev) = last[idx] {
                if now.duration_since(prev) < KEYFRAME_COOLDOWN {
                    return false;
                }
            }
        }
        self.inner.keyframe_needed[idx].store(false, Ordering::Release);
        last[idx] = Some(now);
        true
    }

    pub fn wants_layer(&self, layer: u8) -> bool {
        self.inner.viewers.lock().unwrap().values().any(|v| v.layer.load(Ordering::Relaxed) == layer)
    }

    pub fn has_keyframe_needed(&self, layer: u8) -> bool {
        self.inner.keyframe_needed[layer_index(layer)].load(Ordering::Acquire)
    }

    /// O motor avisa se a camada 720p existe (original maior que 720p). Ao deixar de existir, quem
    /// estava nela passa para a original, que já tem 720p ou menos.
    pub fn set_medium_available(&self, on: bool) {
        if self.inner.medium_available.swap(on, Ordering::AcqRel) == on || on {
            return;
        }
        let viewers: Vec<_> = self.inner.viewers.lock().unwrap().values().cloned().collect();
        for slot in viewers {
            if slot.layer.compare_exchange(LAYER_MEDIUM, LAYER_ORIGINAL, Ordering::AcqRel, Ordering::Acquire).is_ok() {
                slot.auto_layer.store(false, Ordering::Release);
                slot.resync_loss.store(false, Ordering::Release);
                slot.resync.store(true, Ordering::Release);
                slot.layer_notice.store(LAYER_ORIGINAL, Ordering::Release);
                self.request_keyframe_immediate(LAYER_ORIGINAL);
            }
        }
    }

    pub fn medium_available(&self) -> bool {
        self.inner.medium_available.load(Ordering::Acquire)
    }

    /// Camada que o host realmente serve para um pedido: 720p sem a camada 720p vira a original.
    fn served_layer(&self, requested: u8) -> u8 {
        match clamp_layer(requested) {
            LAYER_MEDIUM if !self.medium_available() => LAYER_ORIGINAL,
            l => l,
        }
    }

    pub fn viewer_count(&self) -> usize {
        self.inner.viewers.lock().unwrap().len()
    }

    pub fn total_member_count(&self) -> usize {
        self.members().len()
    }

    pub fn viewer_stats(&self) -> Vec<ViewerStats> {
        self.inner
            .viewers
            .lock()
            .unwrap()
            .values()
            .map(|v| {
                let mut s = v.stats.lock().unwrap().clone();
                s.id = Some(v.id);
                s.relay_slots = v.relay_slots;
                s.free_relay_slots = v.free_slots();
                s.layer = v.layer.load(Ordering::Relaxed);
                s.dropped_frames = v.dropped.load(Ordering::Relaxed);
                s.direct = crate::is_direct(&v.conn);
                s.relay_blocked = v.is_relay_blocked();
                s.rtt_ms = path_rtt_ms(&v.conn);
                s.auto_layer = v.auto_layer.load(Ordering::Relaxed);
                s.manual_hold = v.manual_at.lock().unwrap().is_some_and(|t| t.elapsed() < MANUAL_LAYER_HOLD);
                s
            })
            .collect()
    }

    /// ABR: move só este espectador para outra camada (ex.: 720p quando a conexão dele não aguenta),
    /// sem baixar a qualidade de todo mundo. Só a origem faz isso, e nunca com quem repassa para outros
    /// (os filhos dele recebem a camada original pelo repasse). Devolve `true` se trocou.
    pub fn auto_set_layer(&self, id: EndpointId, layer: u8) -> bool {
        if !self.inner.root {
            return false;
        }
        let Some(slot) = self.inner.viewers.lock().unwrap().get(&id).cloned() else { return false };
        let layer = self.served_layer(layer);
        if layer != LAYER_ORIGINAL && slot.free_slots() < slot.relay_slots {
            return false; // tem filhos na árvore
        }
        let prev = slot.layer.swap(layer, Ordering::AcqRel);
        if prev == layer {
            return false;
        }
        slot.auto_layer.store(layer != LAYER_ORIGINAL, Ordering::Release);
        slot.resync_loss.store(false, Ordering::Release);
        slot.resync.store(true, Ordering::Release);
        slot.layer_notice.store(layer, Ordering::Release);
        self.request_keyframe_immediate(layer);
        true
    }

    // ----- envio -----

    /// Distribui um quadro de vídeo para quem está na camada dele e possui caminho P2P direto.
    pub fn send_video(&self, pkt: &VideoPacket) {
        let viewers: Vec<_> = self.inner.viewers.lock().unwrap().values().cloned().collect();
        let layer = pkt.header.layer;
        for v in viewers.into_iter().filter(|v| v.layer.load(Ordering::Relaxed) == layer) {
            // Protege os relays públicos da n0: nunca envia vídeo contínuo se o hole punch falhou.
            if v.is_relay_blocked() {
                v.resync.store(true, Ordering::Release);
                continue;
            }
            if v.resync.load(Ordering::Acquire) {
                if !pkt.header.keyframe {
                    if v.resync_loss.load(Ordering::Acquire) {
                        v.dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    // Quem estava esperando keyframe precisa pedir um (ex.: hole punch concluiu depois de
                    // HOLEPUNCH_GRACE). Sem isso o espectador ficava preto até o próximo GOP (~3 s).
                    // O cooldown em `take_keyframe_request` impede tempestade.
                    self.inner.keyframe_needed[layer_index(layer)].store(true, Ordering::Release);
                    continue;
                }
                v.resync.store(false, Ordering::Release);
                v.resync_loss.store(false, Ordering::Release);
            }
            if v.video_tx.try_send(pkt.clone()).is_err() {
                v.dropped.fetch_add(1, Ordering::Relaxed);
                v.resync_loss.store(true, Ordering::Release);
                v.resync.store(true, Ordering::Release);
                self.inner.keyframe_needed[layer_index(layer)].store(true, Ordering::Release);
            }
        }
    }

    /// Distribui um frame de áudio por datagrama (apenas em caminhos diretos após a janela inicial).
    pub fn send_audio(&self, header: AudioHeader, opus: &[u8]) {
        let viewers: Vec<_> = self.inner.viewers.lock().unwrap().values().cloned().collect();
        if viewers.is_empty() {
            return;
        }
        let mut v = Vec::with_capacity(AudioHeader::LEN + opus.len());
        header.write(&mut v);
        v.extend_from_slice(opus);
        let b = Bytes::from(v);
        for viewer in viewers {
            if !viewer.is_relay_blocked() {
                let _ = viewer.conn.send_datagram(b.clone());
            }
        }
    }

    pub fn end(&self, reason: &str) {
        for v in self.inner.viewers.lock().unwrap().values() {
            v.conn.close(1u32.into(), reason.as_bytes());
        }
        for (_, (_, tx)) in self.inner.pending.lock().unwrap().drain() {
            let _ = tx.send(false);
        }
    }

    // ----- conexões -----

    pub async fn handle_connection(&self, conn: Connection) -> Result<()> {
        let inc = accept_hello(conn).await?;
        self.handle_incoming(inc).await
    }

    pub async fn handle_incoming(&self, inc: IncomingMedia) -> Result<()> {
        let IncomingMedia { conn, mut send, recv, hello, .. } = inc;
        let id = conn.remote_id();
        let Control::Hello { name, color, decoders, relay_slots, layer, .. } = hello else {
            bail!("esperava Hello");
        };
        let name: String = name.chars().take(24).collect();
        let requested = clamp_layer(layer);
        let layer = self.served_layer(layer);

        // 1. Autorização.
        if self.inner.root {
            if self.inner.banned.lock().unwrap().contains(&id) {
                conn.close(8u32.into(), b"removido pelo host");
                return Ok(());
            }
            let in_room = self.inner.room_members.lock().unwrap().contains(&id);
            let is_approved = self.inner.approved.lock().unwrap().contains(&id);
            if self.inner.room_only.load(Ordering::Relaxed) && !in_room && !is_approved {
                conn.close(11u32.into(), b"sala com senha - entre pela sala");
                return Ok(());
            }
            let needs_ok = !in_room
                && !is_approved
                && match self.policy() {
                    JoinPolicy::Open => false,
                    JoinPolicy::ContactsOrAsk => !self.inner.contacts.lock().unwrap().contains(&id),
                    JoinPolicy::AskAll => true,
                };
            if needs_ok {
                write_control(&mut send, &Control::Pending).await?;
                let (tx, rx) = oneshot::channel();
                let req = JoinRequest { id, name: name.clone(), color: color.clone() };
                self.inner.pending.lock().unwrap().insert(id, (req.clone(), tx));
                let _ = self.inner.events.send(RoomOrHostJoin::req(&req));
                let accepted = tokio::select! {
                    r = rx => r.unwrap_or(false),
                    _ = conn.closed() => false,
                    _ = tokio::time::sleep(APPROVAL_TIMEOUT) => false,
                };
                if self.inner.pending.lock().unwrap().remove(&id).is_some() {
                    let _ = self.inner.events.send(HostEvent::JoinResolved { id });
                }
                if !accepted {
                    conn.close(7u32.into(), b"o host recusou a entrada");
                    return Ok(());
                }
            }
            self.inner.approved.lock().unwrap().insert(id);
        } else {
            let mut ok = false;
            for _ in 0..50 {
                match self.relay_authorized(&id) {
                    Some(true) => {
                        ok = true;
                        break;
                    }
                    Some(false) => break,
                    None => {}
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if !ok {
                conn.close(9u32.into(), b"nao autorizado");
                return Ok(());
            }
        }

        // 2. Se ainda está via relay e já há potenciais pontes P2P na sala, dá até 1,8 s para o hole punching direto;
        //    se não promover para UDP direto, redireciona o espectador para testar as pontes da sala!
        if !crate::is_direct(&conn) && !self.bridge_candidates(id).is_empty() {
            let wait_until = Instant::now() + Duration::from_millis(1800);
            while !crate::is_direct(&conn) && Instant::now() < wait_until {
                tokio::time::sleep(Duration::from_millis(90)).await;
            }
        }

        // 3. Verifica lotação e caminho direto (CGNAT bridge).
        let (is_full, already_in) = {
            let viewers = self.inner.viewers.lock().unwrap();
            let originals = viewers.values().filter(|v| v.layer.load(Ordering::Relaxed) == LAYER_ORIGINAL).count();
            // 720p e 480p saem sempre direto da origem (repassadores só repassam a original).
            let economy = viewers.values().filter(|v| v.layer.load(Ordering::Relaxed) != LAYER_ORIGINAL).count();
            let full = if layer != LAYER_ORIGINAL && self.inner.root {
                economy >= self.inner.max_economy.load(Ordering::Relaxed)
            } else {
                originals >= self.max_direct()
            };
            (full, viewers.contains_key(&id))
        };
        let need_bridge = !crate::is_direct(&conn);
        if (is_full || need_bridge) && !already_in {
            let candidates = self.bridge_candidates(id);
            if !candidates.is_empty() {
                write_control(&mut send, &Control::Redirect { candidates }).await?;
                send.finish()?;
                let _ = self.inner.events.send(HostEvent::Redirected { id, name });
                let _ = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
                return Ok(());
            }
            // Se este nó é apenas um repassador voluntário e está lotado (ou sem caminho direto),
            // recusa para que o espectador tente o próximo candidato da fila (não estoura o upload do repassador!).
            if !self.inner.root {
                let msg: &[u8] = if need_bridge { b"sem caminho direto neste repassador" } else { b"repassador lotado" };
                conn.close(10u32.into(), msg);
                return Ok(());
            }
        }

        let effective_layer = if self.inner.root { layer } else { LAYER_ORIGINAL };
        // Verifica compatibilidade de codec com este novo espectador.
        if self.inner.root {
            if let Some(Control::StreamInfo { video: Some(v), .. }) = &self.inner.info.lock().unwrap()[0] {
                if v.codec != Codec::H264 && !decoders.contains(&v.codec) {
                    let _ = self.inner.events.send(HostEvent::CodecUnsupported {
                        viewer_name: name.clone(),
                        fallback: Codec::H264,
                    });
                }
            }
        }

        let info = self.inner.info.lock().unwrap()[effective_layer as usize].clone();
        if let Some(info) = &info {
            write_control(&mut send, info).await?;
        } else {
            write_control(&mut send, &Control::StreamInfo { video: None, audio: None, title: String::new() }).await?;
        }

        let (video_tx, video_rx) = mpsc::channel(VIEWER_QUEUE);
        let slot = Arc::new(ViewerSlot {
            id,
            conn: conn.clone(),
            connected_at: Instant::now(),
            name: name.clone(),
            color,
            decoders,
            relay_slots,
            layer: AtomicU8::new(effective_layer),
            video_tx,
            resync: AtomicBool::new(true),
            resync_loss: AtomicBool::new(false),
            stats: Mutex::new(ViewerStats { name: name.clone(), ..Default::default() }),
            dropped: AtomicU64::new(0),
            subtree: Mutex::new(Vec::new()),
            auto_layer: AtomicBool::new(false),
            // Pediu uma camada que não existe aqui (ex.: 720p sem a camada 720p, ou 720p/480p num
            // repassador): avisa qual está recebendo de verdade, para a UI não mostrar a qualidade errada.
            layer_notice: AtomicU8::new(if effective_layer != requested { effective_layer } else { NO_NOTICE }),
            manual_at: Mutex::new(None),
        });
        if let Some(old) = self.inner.viewers.lock().unwrap().insert(id, slot.clone()) {
            old.conn.close(4u32.into(), b"replaced");
        }
        self.request_keyframe_immediate(effective_layer);
        let _ = self.inner.events.send(HostEvent::ViewerJoined { id, name: name.clone() });

        let writer = tokio::spawn(video_writer(conn.clone(), video_rx));
        let result = self.viewer_control(&slot, send, recv, info).await;
        writer.abort();
        {
            let mut viewers = self.inner.viewers.lock().unwrap();
            if viewers.get(&id).is_some_and(|s| Arc::ptr_eq(s, &slot)) {
                viewers.remove(&id);
            }
        }
        let _ = self.inner.events.send(HostEvent::ViewerLeft { id, name });
        result
    }

    async fn viewer_control(
        &self,
        slot: &ViewerSlot,
        mut send: SendStream,
        mut recv: RecvStream,
        mut last_info: Option<Control>,
    ) -> Result<()> {
        let mut last_roster: Option<Vec<u8>> = None;
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                msg = read_control(&mut recv) => {
                    match msg? {
                        Control::SetLayer { layer } if self.inner.root => {
                            let next = self.served_layer(layer);
                            let prev = slot.layer.swap(next, Ordering::AcqRel);
                            slot.auto_layer.store(false, Ordering::Release);
                            // Pedido atendido com outra camada (720p sem a camada 720p): avisa a servida.
                            let notice = if next != clamp_layer(layer) { next } else { NO_NOTICE };
                            slot.layer_notice.store(notice, Ordering::Release);
                            *slot.manual_at.lock().unwrap() = Some(Instant::now());
                            if next != prev {
                                slot.resync_loss.store(false, Ordering::Release);
                                slot.resync.store(true, Ordering::Release);
                                self.request_keyframe_immediate(next);
                                last_info = None; // Força envio imediato do StreamInfo da nova camada
                                let next_info = self.inner.info.lock().unwrap()[next as usize].clone();
                                if let Some(info) = next_info {
                                    write_control(&mut send, &info).await?;
                                    last_info = Some(info);
                                }
                            }
                        }
                        Control::RequestKeyframe => {
                            slot.resync_loss.store(true, Ordering::Release);
                            slot.resync.store(true, Ordering::Release);
                            let l = layer_index(slot.layer.load(Ordering::Relaxed));
                            self.inner.keyframe_needed[l].store(true, Ordering::Release);
                        }
                        Control::ReceiverReport { received_kbps, late_frames, audio_lost, .. } => {
                            let mut s = slot.stats.lock().unwrap();
                            s.received_kbps = received_kbps;
                            s.late_frames = late_frames;
                            s.audio_lost = audio_lost;
                        }
                        Control::Subtree { members } => *slot.subtree.lock().unwrap() = members,
                        Control::Ping { t_us } => write_control(&mut send, &Control::Pong { t_us }).await?,
                        _ => {}
                    }
                }
                _ = tick.tick() => {
                    // Se este espectador ficou preso em relay (CGNAT) e um 3º amigo com conexão direta entrou depois,
                    // redireciona dinamicamente para usar esse novo amigo como ponte!
                    if slot.is_relay_blocked() {
                        let candidates = self.bridge_candidates(slot.id);
                        if !candidates.is_empty() {
                            write_control(&mut send, &Control::Redirect { candidates }).await?;
                            let _ = send.finish();
                            return Ok(());
                        }
                    }

                    let notice = slot.layer_notice.swap(NO_NOTICE, Ordering::AcqRel);
                    if notice != NO_NOTICE {
                        let auto = slot.auto_layer.load(Ordering::Acquire);
                        write_control(&mut send, &Control::LayerChanged { layer: notice, auto }).await?;
                    }

                    let l = layer_index(slot.layer.load(Ordering::Relaxed));
                    let info = self.inner.info.lock().unwrap()[l].clone();
                    if info.is_some() && info != last_info {
                        write_control(&mut send, info.as_ref().unwrap()).await?;
                        last_info = info;
                    }
                    if let Some(roster) = self.roster() {
                        let bytes = roster.encode()?;
                        if last_roster.as_ref() != Some(&bytes) {
                            send.write_all(&bytes).await?;
                            last_roster = Some(bytes);
                        }
                    }
                }
                _ = slot.conn.closed() => return Ok(()),
            }
        }
    }

    /// Laço de aceitação simples (usado no CLI).
    pub async fn serve(&self, ep: Endpoint) -> Result<()> {
        while let Some(incoming) = ep.accept().await {
            let host = self.clone();
            tokio::spawn(async move {
                match incoming.await {
                    Ok(conn) if conn.alpn() == ALPN_MEDIA => {
                        if let Err(e) = host.handle_connection(conn).await {
                            tracing::debug!("espectador saiu: {e:#}");
                        }
                    }
                    Ok(conn) => conn.close(5u32.into(), b"alpn"),
                    Err(e) => tracing::debug!("conexão falhou: {e:#}"),
                }
            });
        }
        Ok(())
    }
}

struct RoomOrHostJoin;
impl RoomOrHostJoin {
    fn req(r: &JoinRequest) -> HostEvent {
        HostEvent::JoinRequest(r.clone())
    }
}

/// Prazo de envio de um quadro: no mínimo `FRAME_SEND_DEADLINE`, crescendo com o RTT (3×, até 900 ms)
/// para não abortar quadros válidos em conexões longas (ex.: amigo em outro estado).
fn frame_send_deadline(conn: &Connection) -> Duration {
    let rtt = path_rtt_ms(conn);
    let ms = (rtt * 3.0).clamp(FRAME_SEND_DEADLINE.as_millis() as f64, 900.0);
    Duration::from_millis(ms as u64)
}

/// Janela de reordenação do receptor: 1,5× RTT + 25 ms, entre 60 e 350 ms.
/// Um valor fixo de 35 ms descartava quadros que só estavam atrasados por retransmissão QUIC
/// (que leva ≥ 1 RTT), gerando congelamentos e pedidos de keyframe em internet real.
fn reorder_wait(rtt_ms: f64) -> Duration {
    Duration::from_millis((rtt_ms * 1.5 + 25.0).clamp(60.0, 350.0) as u64)
}

/// Envia até 4 quadros concorrentes por espectador com deadline curto e `reset` para evitar bufferbloat/HoL.
async fn video_writer(conn: Connection, mut rx: mpsc::Receiver<VideoPacket>) {
    let sem = Arc::new(Semaphore::new(4));
    while let Some(pkt) = rx.recv().await {
        let Ok(permit) = sem.clone().acquire_owned().await else { return };
        let conn2 = conn.clone();
        let deadline = frame_send_deadline(&conn);
        tokio::spawn(async move {
            let _permit = permit;
            let Ok(mut s) = conn2.open_uni().await else { return };
            // Quadro mais antigo tem prioridade maior: o decoder precisa deles em ordem, e priorizar o
            // mais novo fazia o anterior chegar por último (ou estourar o prazo) sob congestionamento.
            let _ = s.set_priority(-((pkt.header.seq & 0x3FFF_FFFF) as i32));
            let res = tokio::time::timeout(deadline, async {
                s.write_all(&pkt.wire).await?;
                s.finish()?;
                anyhow::Ok(())
            })
            .await;
            if !matches!(res, Ok(Ok(()))) {
                // Aborta retransmissão QUIC de quadro atrasado para não segurar banda nem subir ping.
                let _ = s.reset(1u32.into());
            }
        });
    }
}

// ---------------------------------------------------------------------------------------------
// Espectador

#[derive(Debug)]
pub enum MediaEvent {
    Info(Control),
    Roster(Control),
    Redirect(Vec<EndpointId>),
    Video { header: VideoHeader, data: Bytes },
    Audio { header: AudioHeader, data: Bytes },
    Ended(String),
    /// O host trocou a nossa camada (`auto = true`: ABR rebaixou para 480p por causa da nossa conexão).
    LayerChanged { layer: u8, auto: bool },
}

#[derive(Debug, Clone)]
pub struct JoinOptions {
    pub name: String,
    pub color: String,
    pub decoders: Vec<Codec>,
    pub relay_slots: u8,
    pub layer: u8,
}

enum Attempt {
    Joined(Connection, SendStream, RecvStream, Control),
    Redirect(Vec<EndpointId>),
}

async fn attempt(ep: &Endpoint, node: EndpointId, hello: &Control, on_pending: &mut (dyn FnMut() + Send)) -> Result<Attempt> {
    let conn = tokio::time::timeout(Duration::from_secs(20), ep.connect(node, ALPN_MEDIA))
        .await
        .map_err(|_| anyhow!("não foi possível alcançar quem transmite (offline ou sem caminho de rede)"))?
        .context("conectando")?;
    let (mut send, mut recv) = conn.open_bi().await?;
    write_control(&mut send, hello).await?;
    let mut first = read_control(&mut recv).await;
    if matches!(first, Ok(Control::Pending)) {
        on_pending();
        first = read_control(&mut recv).await;
    }
    match first {
        Ok(Control::Redirect { candidates }) => {
            conn.close(0u32.into(), b"redirect");
            Ok(Attempt::Redirect(candidates.iter().filter_map(|b| EndpointId::from_bytes(b).ok()).collect()))
        }
        Ok(first) => Ok(Attempt::Joined(conn, send, recv, first)),
        Err(_) => {
            let reason = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await.map(close_reason);
            Err(anyhow!("{}", reason.unwrap_or_else(|_| "conexão encerrada".into())))
        }
    }
}

pub struct MediaViewer {
    conn: Connection,
    connected_at: Instant,
    control: mpsc::UnboundedSender<Control>,
}

impl MediaViewer {
    pub async fn connect(
        ep: &Endpoint,
        host: EndpointId,
        candidates_hint: Vec<EndpointId>,
        opts: JoinOptions,
        on_pending: &mut (dyn FnMut() + Send),
    ) -> Result<(Self, mpsc::Receiver<MediaEvent>, EndpointId)> {
        let hello = Control::Hello {
            version: PROTOCOL_VERSION,
            origin: *host.as_bytes(),
            name: opts.name,
            color: opts.color,
            decoders: opts.decoders,
            relay_slots: opts.relay_slots,
            layer: opts.layer,
        };
        let mut frontier = if candidates_hint.is_empty() { vec![host] } else { candidates_hint };
        if !frontier.contains(&host) {
            frontier.push(host);
        }
        let mut tried = HashSet::new();
        let mut last_err = None;
        let mut joined = None;
        'levels: for _depth in 0..5 {
            let mut next = Vec::new();
            for node in frontier.drain(..) {
                if node == ep.id() || !tried.insert(node) {
                    continue;
                }
                match attempt(ep, node, &hello, on_pending).await {
                    Ok(Attempt::Joined(c, s, r, first)) => {
                        joined = Some((c, s, r, first, node));
                        break 'levels;
                    }
                    Ok(Attempt::Redirect(c)) => next.extend(c),
                    Err(e) => {
                        let msg = format!("{e:#}");
                        if msg.contains("recusou") || msg.contains("removido") || msg.contains("versao") {
                            return Err(e);
                        }
                        last_err = Some(e);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        let Some((conn, send, recv, first, upstream)) = joined else {
            return Err(last_err.unwrap_or_else(|| anyhow!("nenhum nó da transmissão aceitou a conexão")));
        };
        let (s, r) = Self::run(conn, send, recv, first).await?;
        Ok((s, r, upstream))
    }

    async fn run(
        conn: Connection,
        mut send: SendStream,
        mut recv: RecvStream,
        first: Control,
    ) -> Result<(Self, mpsc::Receiver<MediaEvent>)> {
        let connected_at = Instant::now();
        let (tx, rx) = mpsc::channel(256);
        tx.send(MediaEvent::Info(first)).await.ok();

        let (control_tx, mut control_rx) = mpsc::unbounded_channel::<Control>();
        // Controle.
        {
            let tx = tx.clone();
            let conn2 = conn.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        out = control_rx.recv() => {
                            let Some(m) = out else { break };
                            if write_control(&mut send, &m).await.is_err() { break; }
                        }
                        msg = read_control(&mut recv) => {
                            match msg {
                                Ok(m @ Control::StreamInfo { .. }) => { let _ = tx.send(MediaEvent::Info(m)).await; }
                                Ok(m @ Control::Roster { .. }) => { let _ = tx.send(MediaEvent::Roster(m)).await; }
                                Ok(Control::Redirect { candidates }) => {
                                    let ids = candidates.iter().filter_map(|b| EndpointId::from_bytes(b).ok()).collect();
                                    let _ = tx.send(MediaEvent::Redirect(ids)).await;
                                    break;
                                }
                                Ok(Control::Ended { reason }) => {
                                    let _ = tx.send(MediaEvent::Ended(reason)).await;
                                    return;
                                }
                                Ok(Control::LayerChanged { layer, auto }) => {
                                    let _ = tx.send(MediaEvent::LayerChanged { layer, auto }).await;
                                }
                                Ok(_) => {}
                                Err(_) => break,
                            }
                        }
                    }
                }
                let reason = close_reason(conn2.closed().await);
                let _ = tx.send(MediaEvent::Ended(reason)).await;
            });
        }
        // Áudio por datagramas.
        {
            let tx = tx.clone();
            let conn2 = conn.clone();
            tokio::spawn(async move {
                while let Ok(d) = conn2.read_datagram().await {
                    if let Ok((header, _)) = AudioHeader::read(&d) {
                        let data = d.slice(AudioHeader::LEN..);
                        if tx.send(MediaEvent::Audio { header, data }).await.is_err() {
                            break;
                        }
                    }
                }
            });
        }
        // Vídeo: lê streams em paralelo com janela de reordenação proporcional ao RTT, sem Head-of-Line blocking.
        {
            let conn2 = conn.clone();
            let (arr_tx, mut arr_rx) = mpsc::channel::<Result<(VideoHeader, Bytes)>>(32);
            tokio::spawn(async move {
                while let Ok(mut s) = conn2.accept_uni().await {
                    let arr_tx = arr_tx.clone();
                    tokio::spawn(async move {
                        // Maior que o prazo máximo do emissor (900 ms): quem aborta quadro atrasado é o emissor (`reset`).
                        let res = tokio::time::timeout(Duration::from_millis(1200), s.read_to_end(MAX_FRAME)).await;
                        let item = match res {
                            Ok(Ok(buf)) => match VideoHeader::read(&buf) {
                                Ok((h, _)) => Ok((h, Bytes::from(buf).slice(VideoHeader::LEN..))),
                                Err(e) => Err(e),
                            },
                            _ => Err(anyhow!("quadro abortado/atrasado")),
                        };
                        let _ = arr_tx.send(item).await;
                    });
                }
            });
            let control = control_tx.clone();
            let conn_rtt = conn.clone();
            tokio::spawn(async move {
                // Máximo de quadros segurados aguardando a lacuna (~350 ms a 60 fps).
                const HOLD_MAX: usize = 24;
                let mut wait = reorder_wait(path_rtt_ms(&conn_rtt));
                let mut wait_updated = Instant::now();
                let mut next_seq: Option<u64> = None;
                let mut waiting_key = false;
                let mut active_layer: Option<u8> = None;
                // Quadros comuns de uma camada que ainda não começou (sem keyframe dela), guardados por pouco tempo.
                let mut early: Vec<(Instant, VideoHeader, Bytes)> = Vec::new();
                let mut hold: BTreeMap<u64, (Instant, VideoHeader, Bytes)> = BTreeMap::new();
                let mut flush_tick = tokio::time::interval(Duration::from_millis(12));

                loop {
                    tokio::select! {
                        item = arr_rx.recv() => {
                            let Some(item) = item else { break };
                            let Ok((header, data)) = item else {
                                if !waiting_key {
                                    waiting_key = true;
                                    let _ = control.send(Control::RequestKeyframe);
                                }
                                continue;
                            };
                            // Mudou de camada (ex.: SetLayer ORIGINAL <-> 480p): reinicia sequência na hora!
                            if active_layer != Some(header.layer) {
                                // A camada só começa num keyframe dela. Os quadros vão em streams paralelos, então
                                // o quadro seguinte (pequeno) costuma chegar antes do keyframe (grande): antes isso
                                // virava pedido de keyframe e o host pulava quadros até o próximo (~1 s de tela
                                // preta ao entrar, e o ABR lia os pulos como rede ruim). Um quadro comum de outra
                                // camada também pode ser resto da anterior ainda em trânsito, que fazia o
                                // espectador voltar para ela. Agora esses quadros esperam o keyframe; se juntar
                                // muitos em 1 s, o keyframe se perdeu: troca e pede outro.
                                if !header.keyframe {
                                    early.retain(|(t, ..)| t.elapsed() < EARLY_MAX_AGE);
                                    if early.len() + 1 < STRAY_MAX {
                                        early.push((Instant::now(), header, data));
                                        continue;
                                    }
                                }
                                active_layer = Some(header.layer);
                                hold.clear();
                                next_seq = None;
                                if header.keyframe {
                                    // Os que chegaram antes do keyframe entram na fila de reordenação.
                                    for (t, h, d) in early.drain(..) {
                                        if h.layer == header.layer && h.seq > header.seq {
                                            hold.insert(h.seq, (t, h, d));
                                        }
                                    }
                                }
                                early.clear();
                                waiting_key = !header.keyframe;
                                if waiting_key {
                                    let _ = control.send(Control::RequestKeyframe);
                                    continue;
                                }
                            }
                            if header.keyframe {
                                // Keyframe limpa qualquer lacuna anterior na hora.
                                hold.retain(|&seq, _| seq > header.seq);
                                waiting_key = false;
                                next_seq = Some(header.seq + 1);
                                if tx.send(MediaEvent::Video { header, data }).await.is_err() {
                                    return;
                                }
                            } else if let Some(exp) = next_seq {
                                if header.seq < exp {
                                    continue; // atrasado
                                } else if header.seq == exp && !waiting_key {
                                    next_seq = Some(exp + 1);
                                    if tx.send(MediaEvent::Video { header, data }).await.is_err() {
                                        return;
                                    }
                                } else if !waiting_key {
                                    hold.insert(header.seq, (Instant::now(), header, data));
                                }
                            } else {
                                waiting_key = true;
                                let _ = control.send(Control::RequestKeyframe);
                            }

                            // Drena quadros consecutivos que já estavam no buffer de reordenação.
                            while let Some(exp) = next_seq {
                                let Some((_, h, d)) = hold.remove(&exp) else { break };
                                next_seq = Some(exp + 1);
                                if tx.send(MediaEvent::Video { header: h, data: d }).await.is_err() {
                                    return;
                                }
                            }
                            if hold.len() > HOLD_MAX {
                                hold.clear();
                                waiting_key = true;
                                let _ = control.send(Control::RequestKeyframe);
                            }
                        }
                        _ = flush_tick.tick(), if !hold.is_empty() => {
                            if wait_updated.elapsed() >= Duration::from_millis(500) {
                                wait = reorder_wait(path_rtt_ms(&conn_rtt));
                                wait_updated = Instant::now();
                            }
                            if let Some((_, (t, _, _))) = hold.iter().next() {
                                if t.elapsed() >= wait {
                                    hold.clear();
                                    waiting_key = true;
                                    let _ = control.send(Control::RequestKeyframe);
                                }
                            }
                        }
                    }
                }
            });
        }
        Ok((Self { conn, connected_at, control: control_tx }, rx))
    }

    pub fn send(&self, msg: Control) -> Result<()> {
        self.control.send(msg).map_err(|_| anyhow!("sessão encerrada"))
    }

    pub fn set_layer(&self, layer: u8) -> Result<()> {
        self.send(Control::SetLayer { layer })
    }

    pub fn request_keyframe(&self) {
        let _ = self.control.send(Control::RequestKeyframe);
    }

    pub fn is_direct(&self) -> bool {
        crate::is_direct(&self.conn)
    }

    pub fn is_relay_blocked(&self) -> bool {
        !crate::is_direct(&self.conn) && self.connected_at.elapsed() >= HOLEPUNCH_GRACE
    }

    pub fn rtt_ms(&self) -> f64 {
        path_rtt_ms(&self.conn)
    }

    pub fn close(&self) {
        self.conn.close(0u32.into(), b"bye");
    }
}

pub fn now_us() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arca_proto::LAYER_ECONOMY;

    #[test]
    fn keyframe_cooldown_blocks_storm_unless_forced() {
        let id = iroh::SecretKey::generate().public();
        let (host, _rx) = MediaHost::new(id, true);
        // Primeiro pedido é imediato (force inicial = true).
        assert!(host.take_keyframe_request(0));
        // Pedido consecutivo vindo de espectador instável deve ser segurado pelo cooldown (1,2 s).
        host.inner.keyframe_needed[0].store(true, Ordering::Release);
        assert!(!host.take_keyframe_request(0));
        // Mudança explícita de formato/camada (`request_keyframe_immediate`) fura o cooldown.
        host.request_keyframe_immediate(0);
        assert!(host.take_keyframe_request(0));
    }

    fn info(layer: u8) -> Control {
        Control::StreamInfo {
            video: Some(arca_proto::VideoInfo {
                codec: Codec::H264,
                width: if layer == 0 { 1920 } else { 854 },
                height: if layer == 0 { 1080 } else { 480 },
                fps: 60,
                bitrate_kbps: 8000,
                encoder: "teste".into(),
            }),
            audio: None,
            title: format!("camada {layer}"),
        }
    }

    fn frame(seq: u64, layer: u8) -> VideoPacket {
        let header = VideoHeader { seq, pts_us: now_us(), keyframe: seq == 0, layer };
        VideoPacket::new(header, &vec![(seq % 251) as u8; 24_000])
    }

    /// Próximo `LayerChanged` recebido pelo espectador (ignora vídeo e outros eventos), em até 3 s.
    async fn next_notice(rx: &mut mpsc::UnboundedReceiver<MediaEvent>) -> Option<(u8, bool)> {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Ok(Some(MediaEvent::LayerChanged { layer, auto })) =
                tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
            {
                return Some((layer, auto));
            }
        }
        None
    }

    /// Host e espectador reais (QUIC local): quadros chegam completos e em ordem, e o rebaixamento
    /// automático do ABR chega ao espectador como `LayerChanged { auto: true }` + StreamInfo da 480p.
    #[tokio::test]
    async fn video_in_order_and_auto_layer_notice() {
        let ep_h = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_MEDIA.to_vec()]).await;
        let ep_v = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_MEDIA.to_vec()]).await;
        let (host, _ev) = MediaHost::new(ep_h.id(), true);
        host.set_policy(JoinPolicy::Open);
        host.set_info(0, info(0));
        host.set_info(1, info(1));
        let srv = tokio::spawn({
            let (h, ep) = (host.clone(), ep_h.clone());
            async move { h.serve(ep).await }
        });

        let opts = JoinOptions { name: "Viewer".into(), color: "#6EA8FE".into(), decoders: vec![Codec::H264], relay_slots: 0, layer: 0 };
        let (viewer, mut rx, _up) = MediaViewer::connect(&ep_v, ep_h.id(), Vec::new(), opts, &mut || {}).await.unwrap();

        let (ev_tx, mut ev_rx) = mpsc::unbounded_channel();
        let pump = tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                let _ = ev_tx.send(ev);
            }
        });

        // Espera o espectador entrar e o caminho ficar direto (localhost).
        let t0 = Instant::now();
        while !(host.viewer_count() == 1 && viewer.is_direct()) {
            assert!(t0.elapsed() < Duration::from_secs(10), "espectador não conectou direto");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        for seq in 0..40 {
            host.send_video(&frame(seq, LAYER_ORIGINAL));
            tokio::time::sleep(Duration::from_millis(4)).await;
        }
        let mut got = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while got.len() < 40 && Instant::now() < deadline {
            if let Ok(Some(MediaEvent::Video { header, data })) = tokio::time::timeout(Duration::from_millis(200), ev_rx.recv()).await {
                assert_eq!(data.len(), 24_000);
                assert!(data.iter().all(|&b| b == (header.seq % 251) as u8), "quadro corrompido");
                got.push(header.seq);
            }
        }
        assert_eq!(got, (0..40).collect::<Vec<_>>(), "quadros perdidos ou fora de ordem");

        // ABR rebaixa só este espectador.
        assert!(host.auto_set_layer(ep_v.id(), LAYER_ECONOMY));
        assert!(host.viewer_stats()[0].auto_layer);
        let (mut notice, mut eco_info) = (false, false);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !(notice && eco_info) && Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(200), ev_rx.recv()).await {
                Ok(Some(MediaEvent::LayerChanged { layer, auto })) => {
                    assert_eq!((layer, auto), (LAYER_ECONOMY, true));
                    notice = true;
                }
                Ok(Some(MediaEvent::Info(Control::StreamInfo { title, .. }))) if title == "camada 1" => eco_info = true,
                _ => {}
            }
        }
        assert!(notice, "espectador não recebeu LayerChanged");
        assert!(eco_info, "espectador não recebeu StreamInfo da 480p");
        assert!(host.has_keyframe_needed(LAYER_ECONOMY), "troca de camada deve pedir keyframe");
        // Quadros pulados até o keyframe da camada nova não são perda de rede: contá-los fazia o ABR
        // rebaixar de novo quem acabou de trocar de camada.
        let before = host.viewer_stats()[0].dropped_frames;
        for seq in 1..10 {
            host.send_video(&frame(seq, LAYER_ECONOMY));
        }
        assert_eq!(host.viewer_stats()[0].dropped_frames, before, "espera do keyframe contada como perda");

        // Escolha manual do espectador desfaz o modo automático.
        viewer.set_layer(LAYER_ORIGINAL).unwrap();
        let t0 = Instant::now();
        while host.viewer_stats()[0].layer != LAYER_ORIGINAL {
            assert!(t0.elapsed() < Duration::from_secs(3));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let s = &host.viewer_stats()[0];
        assert!(!s.auto_layer && s.manual_hold);

        // Sem a camada 720p (original de 720p ou menos), o ABR não tem para onde descer além da 480p.
        assert!(!host.auto_set_layer(ep_v.id(), LAYER_MEDIUM));
        host.set_medium_available(true);
        assert!(host.auto_set_layer(ep_v.id(), LAYER_MEDIUM));
        assert_eq!(host.viewer_stats()[0].layer, LAYER_MEDIUM);
        // A camada 720p some (ex.: encoder caiu para software 720p): o espectador volta para a original.
        host.set_medium_available(false);
        let s = &host.viewer_stats()[0];
        assert_eq!((s.layer, s.auto_layer), (LAYER_ORIGINAL, false));
        assert_eq!(next_notice(&mut ev_rx).await, Some((LAYER_ORIGINAL, false)), "aviso da volta para a original");

        // Pedir 720p sem a camada 720p: recebe a original e é avisado disso (a UI mostra a qualidade real).
        viewer.set_layer(LAYER_MEDIUM).unwrap();
        assert_eq!(next_notice(&mut ev_rx).await, Some((LAYER_ORIGINAL, false)), "aviso da camada servida");
        assert_eq!(host.viewer_stats()[0].layer, LAYER_ORIGINAL);

        viewer.close();
        pump.abort();
        srv.abort();
        ep_v.close().await;
        ep_h.close().await;
    }

    #[test]
    fn medium_layer_maps_to_original_when_missing() {
        let id = iroh::SecretKey::generate().public();
        let (host, _rx) = MediaHost::new(id, true);
        assert_eq!(host.served_layer(LAYER_MEDIUM), LAYER_ORIGINAL);
        assert_eq!(host.served_layer(LAYER_ECONOMY), LAYER_ECONOMY);
        assert_eq!(host.served_layer(200), LAYER_ECONOMY); // valor desconhecido vindo da rede
        host.set_medium_available(true);
        assert_eq!(host.served_layer(LAYER_MEDIUM), LAYER_MEDIUM);
    }

    #[test]
    fn reorder_wait_follows_rtt_within_bounds() {
        assert_eq!(reorder_wait(0.0), Duration::from_millis(60)); // LAN
        assert_eq!(reorder_wait(40.0), Duration::from_millis(85)); // mesma cidade
        assert_eq!(reorder_wait(150.0), Duration::from_millis(250));
        assert_eq!(reorder_wait(900.0), Duration::from_millis(350)); // teto
    }
}
