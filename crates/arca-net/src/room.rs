//! Sala compartilhada P2P estilo Discord (`ALPN_ROOM`):
//! - Um anfitrião coordena a lista de participantes, política de entrada (aprovação/remoção)
//!   e o quadro de transmissões ativas (até `MAX_ROOM_STREAMS = 2` simultâneas).
//! - Qualquer membro aprovado na sala pode iniciar ou parar sua própria transmissão de tela;
//!   o vídeo flui direto do PC de quem transmite para quem assiste (sem sobrecarregar o anfitrião).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use arca_proto::{
    clean_text, Codec, Mark, RoomExtra, RoomMemberInfo, RoomMsg, RoomSnapshot, RoomStreamInfo, ALPN_ROOM, MAX_CHAT_CHARS,
    MAX_CONTROL, MAX_MARK_POINTS, MAX_ROOM_STREAMS, PROTOCOL_VERSION, ROOM_CHAT_HISTORY, ROOM_EXTRA_VERSION,
    ERR_PASSWORD_REQUIRED, ERR_PASSWORD_WRONG};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointId};
use tokio::sync::{mpsc, oneshot, watch};

use crate::media::{JoinPolicy, JoinRequest};

const APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);

async fn read_frame(recv: &mut RecvStream) -> Result<Vec<u8>> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_CONTROL {
        bail!("mensagem de sala grande demais ({len})");
    }
    let mut body = vec![0u8; len];
    recv.read_exact(&mut body).await?;
    Ok(body)
}

async fn read_room(recv: &mut RecvStream) -> Result<RoomMsg> {
    RoomMsg::decode(&read_frame(recv).await?)
}

async fn write_extra(send: &mut SendStream, msg: &RoomExtra) -> Result<()> {
    send.write_all(&msg.encode()?).await?;
    Ok(())
}

/// Próxima mensagem extra. `Ok(None)` = mensagem que esta versão não conhece (pulada, o stream segue).
async fn read_extra(recv: &mut RecvStream) -> Result<Option<RoomExtra>> {
    let body = read_frame(recv).await?;
    Ok(RoomExtra::decode(&body).ok())
}

/// Ritmo máximo por pessoa (balde de fichas).
struct Bucket {
    tokens: f64,
    burst: f64,
    per_sec: f64,
    at: Instant,
}

impl Bucket {
    fn new(burst: f64, per_sec: f64) -> Self {
        Self { tokens: burst, burst, per_sec, at: Instant::now() }
    }

    fn take(&mut self) -> bool {
        self.tokens = (self.tokens + self.at.elapsed().as_secs_f64() * self.per_sec).min(self.burst);
        self.at = Instant::now();
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

/// Limites de ritmo de uma pessoa nos extras da sala.
struct ExtraGates {
    chat: Bucket,
    strokes: Bucket,
    pings: Bucket,
}

impl ExtraGates {
    fn new() -> Self {
        // Chat como nas mensagens entre contatos; traços chegam em pedaços a cada ~40 ms enquanto a
        // pessoa desenha.
        Self { chat: Bucket::new(15.0, 2.0), strokes: Bucket::new(80.0, 40.0), pings: Bucket::new(4.0, 1.5) }
    }

    fn admits(&mut self, msg: &RoomExtra) -> bool {
        match msg {
            RoomExtra::Chat { .. } => self.chat.take(),
            RoomExtra::Mark { mark: Mark::Ping { .. }, .. } => self.pings.take(),
            RoomExtra::Mark { .. } => self.strokes.take(),
            _ => true,
        }
    }
}

/// Chat e escolhas de desenho guardados pelo anfitrião (só na memória, somem quando a sala fecha).
#[derive(Default)]
struct ExtraState {
    chat: VecDeque<RoomExtra>,
    /// Transmissões em que quem transmite desligou desenhos e pings.
    marks_off: HashSet<[u8; 32]>,
}

async fn write_room(send: &mut SendStream, msg: &RoomMsg) -> Result<()> {
    send.write_all(&msg.encode()?).await?;
    Ok(())
}

fn close_reason(e: iroh::endpoint::ConnectionError) -> String {
    match e {
        iroh::endpoint::ConnectionError::ApplicationClosed(c) => String::from_utf8_lossy(&c.reason).to_string(),
        other => other.to_string(),
    }
}

#[derive(Debug, Clone)]
pub enum RoomHostEvent {
    MemberJoined { id: EndpointId, name: String },
    MemberLeft { id: EndpointId, name: String },
    JoinRequest(JoinRequest),
    JoinResolved { id: EndpointId },
    Updated(RoomSnapshot),
    /// Chat, desenho ou ping de outra pessoa (já conferido e com o autor preenchido), ou a lista de quem
    /// entende os extras.
    Extra(RoomExtra),
}

struct Participant {
    id: EndpointId,
    conn: Connection,
    name: String,
    color: String,
    decoders: Vec<Codec>,
    stream: Mutex<Option<RoomStreamInfo>>,
    tx: mpsc::UnboundedSender<RoomMsg>,
    /// Stream de extras (chat/desenhos), quando a versão dele entende.
    extra: Mutex<Option<mpsc::UnboundedSender<RoomExtra>>>,
}

struct RoomHostInner {
    self_id: EndpointId,
    active: AtomicBool,
    owner_profile: Mutex<(String, String, Vec<Codec>)>,
    owner_stream: Mutex<Option<RoomStreamInfo>>,
    policy: AtomicU8,
    contacts: Mutex<HashSet<EndpointId>>,
    approved: Mutex<HashSet<EndpointId>>,
    banned: Mutex<HashSet<EndpointId>>,
    pending: Mutex<HashMap<EndpointId, (JoinRequest, oneshot::Sender<bool>)>>,
    participants: Mutex<HashMap<EndpointId, Arc<Participant>>>,
    events: mpsc::UnboundedSender<RoomHostEvent>,
    /// Senha da sala (só fica na memória de quem hospeda).
    password: Mutex<Option<String>>,
    /// Erros de senha por pessoa: (quantidade, primeiro erro da janela).
    pw_failures: Mutex<HashMap<EndpointId, (u32, std::time::Instant)>>,
    extra: Mutex<ExtraState>,
}

/// Erros de senha permitidos por pessoa antes de bloquear, e por quanto tempo.
const PW_MAX_FAILURES: u32 = 5;
const PW_BLOCK: Duration = Duration::from_secs(600);

fn same_secret(a: &str, b: &str) -> bool {
    // Comparação em tempo constante (não revela quantos caracteres batem).
    let (a, b) = (a.as_bytes(), b.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Coordenador local quando este nó cria/hospeda uma sala.
#[derive(Clone)]
pub struct RoomHost {
    inner: Arc<RoomHostInner>,
}

impl RoomHost {
    pub fn new(self_id: EndpointId, nick: String, color: String) -> (Self, mpsc::UnboundedReceiver<RoomHostEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let inner = Arc::new(RoomHostInner {
            self_id,
            active: AtomicBool::new(false),
            owner_profile: Mutex::new((nick, color, vec![Codec::H264, Codec::Hevc, Codec::Av1])),
            owner_stream: Mutex::new(None),
            policy: AtomicU8::new(1), // ContactsOrAsk
            contacts: Mutex::new(HashSet::new()),
            approved: Mutex::new(HashSet::new()),
            banned: Mutex::new(HashSet::new()),
            pending: Mutex::new(HashMap::new()),
            participants: Mutex::new(HashMap::new()),
            events: tx,
            password: Mutex::new(None),
            pw_failures: Mutex::new(HashMap::new()),
            extra: Mutex::default(),
        });
        (Self { inner }, rx)
    }

    pub fn open(&self, policy: JoinPolicy) {
        self.inner.approved.lock().unwrap().clear();
        self.inner.banned.lock().unwrap().clear();
        self.inner.pending.lock().unwrap().clear();
        *self.inner.extra.lock().unwrap() = ExtraState::default();
        self.set_policy(policy);
        self.inner.active.store(true, Ordering::Release);
        self.broadcast_state();
    }

    /// Define ou remove a senha da sala (vazia = sem senha). Quem já entrou continua na sala.
    pub fn set_password(&self, password: Option<String>) {
        let pw = password.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
        *self.inner.password.lock().unwrap() = pw;
        self.inner.pw_failures.lock().unwrap().clear();
    }

    pub fn has_password(&self) -> bool {
        self.inner.password.lock().unwrap().is_some()
    }

    fn pw_blocked(&self, id: &EndpointId) -> bool {
        let mut f = self.inner.pw_failures.lock().unwrap();
        match f.get(id) {
            Some((_, since)) if since.elapsed() > PW_BLOCK => {
                f.remove(id);
                false
            }
            Some((n, _)) => *n >= PW_MAX_FAILURES,
            None => false,
        }
    }

    fn pw_failed(&self, id: EndpointId) {
        let mut f = self.inner.pw_failures.lock().unwrap();
        let e = f.entry(id).or_insert((0, std::time::Instant::now()));
        e.0 += 1;
    }

    pub fn is_open(&self) -> bool {
        self.inner.active.load(Ordering::Acquire)
    }

    pub fn close(&self, reason: &str) {
        self.inner.active.store(false, Ordering::Release);
        *self.inner.owner_stream.lock().unwrap() = None;
        for (_, p) in self.inner.participants.lock().unwrap().drain() {
            let _ = p.tx.send(RoomMsg::Closed { reason: reason.to_string() });
            p.conn.close(1u32.into(), reason.as_bytes());
        }
        for (_, (_, tx)) in self.inner.pending.lock().unwrap().drain() {
            let _ = tx.send(false);
        }
    }

    pub fn set_owner_profile(&self, nick: String, color: String, decoders: Vec<Codec>) {
        *self.inner.owner_profile.lock().unwrap() = (nick, color, decoders);
        if self.is_open() {
            self.broadcast_state();
        }
    }

    pub fn set_owner_stream(&self, stream: Option<RoomStreamInfo>) -> Result<()> {
        if stream.is_some() {
            let others_streaming = self
                .inner
                .participants
                .lock()
                .unwrap()
                .values()
                .filter(|p| p.stream.lock().unwrap().is_some())
                .count();
            if others_streaming >= MAX_ROOM_STREAMS {
                bail!("já existem {MAX_ROOM_STREAMS} transmissões simultâneas na sala");
            }
        }
        *self.inner.owner_stream.lock().unwrap() = stream;
        if self.is_open() {
            self.broadcast_state();
        }
        Ok(())
    }

    pub fn set_policy(&self, p: JoinPolicy) {
        let v = match p {
            JoinPolicy::Open => 0,
            JoinPolicy::ContactsOrAsk => 1,
            JoinPolicy::AskAll => 2,
        };
        self.inner.policy.store(v, Ordering::Relaxed);
    }

    pub fn policy(&self) -> JoinPolicy {
        match self.inner.policy.load(Ordering::Relaxed) {
            0 => JoinPolicy::Open,
            2 => JoinPolicy::AskAll,
            _ => JoinPolicy::ContactsOrAsk,
        }
    }

    pub fn set_contacts(&self, ids: impl IntoIterator<Item = EndpointId>) {
        *self.inner.contacts.lock().unwrap() = ids.into_iter().collect();
    }

    pub fn pending_requests(&self) -> Vec<JoinRequest> {
        self.inner.pending.lock().unwrap().values().map(|(r, _)| r.clone()).collect()
    }

    pub fn respond(&self, id: EndpointId, accept: bool) {
        if let Some((_, tx)) = self.inner.pending.lock().unwrap().remove(&id) {
            let _ = tx.send(accept);
        }
        let _ = self.inner.events.send(RoomHostEvent::JoinResolved { id });
    }

    pub fn kick(&self, id: EndpointId) {
        self.inner.banned.lock().unwrap().insert(id);
        self.inner.approved.lock().unwrap().remove(&id);
        if let Some(p) = self.inner.participants.lock().unwrap().remove(&id) {
            let _ = p.tx.send(RoomMsg::Closed { reason: "removido da sala".into() });
            p.conn.close(8u32.into(), b"removido da sala");
        }
        self.broadcast_state();
    }

    /// Todos os IDs atualmente na sala (para autorizar automaticamente nas transmissões P2P dos membros).
    pub fn member_ids(&self) -> Vec<EndpointId> {
        let mut out = vec![self.inner.self_id];
        out.extend(self.inner.participants.lock().unwrap().keys().copied());
        out
    }

    pub fn snapshot(&self) -> RoomSnapshot {
        let (owner_name, owner_color, owner_dec) = self.inner.owner_profile.lock().unwrap().clone();
        let mut members = Vec::new();
        let mut streams = Vec::new();
        let mut common: HashSet<Codec> = owner_dec.into_iter().collect();
        common.insert(Codec::H264);

        members.push(RoomMemberInfo {
            id: *self.inner.self_id.as_bytes(),
            name: owner_name.clone(),
            color: owner_color,
            is_owner: true,
            direct: true,
            rtt_ms: 0,
        });
        if let Some(s) = self.inner.owner_stream.lock().unwrap().clone() {
            streams.push(s);
        }

        let parts: Vec<_> = self.inner.participants.lock().unwrap().values().cloned().collect();
        for p in parts {
            let p_set: HashSet<Codec> = p.decoders.iter().copied().collect();
            common.retain(|c| *c == Codec::H264 || p_set.contains(c));
            members.push(RoomMemberInfo {
                id: *p.id.as_bytes(),
                name: p.name.clone(),
                color: p.color.clone(),
                is_owner: false,
                direct: crate::is_direct(&p.conn),
                rtt_ms: crate::path_rtt_ms(&p.conn) as u16,
            });
            if let Some(s) = p.stream.lock().unwrap().clone() {
                streams.push(s);
            }
        }

        let mut common_codecs = vec![Codec::H264];
        if common.contains(&Codec::Hevc) {
            common_codecs.push(Codec::Hevc);
        }
        if common.contains(&Codec::Av1) {
            common_codecs.push(Codec::Av1);
        }

        RoomSnapshot { room_id: *self.inner.self_id.as_bytes(), owner_name, members, streams, common_codecs }
    }

    pub fn broadcast_state(&self) {
        if !self.is_open() {
            return;
        }
        let snap = self.snapshot();
        let msg = RoomMsg::State(snap.clone());
        for p in self.inner.participants.lock().unwrap().values() {
            let _ = p.tx.send(msg.clone());
        }
        let _ = self.inner.events.send(RoomHostEvent::Updated(snap));
    }

    pub async fn handle_connection(&self, conn: Connection) -> Result<()> {
        if !self.is_open() {
            conn.close(6u32.into(), b"esta sala nao esta aberta agora");
            return Ok(());
        }
        let id = conn.remote_id();
        if self.inner.banned.lock().unwrap().contains(&id) {
            conn.close(8u32.into(), b"removido da sala");
            return Ok(());
        }
        let (mut send, mut recv) = conn.accept_bi().await.context("controle da sala")?;
        let (name, color, decoders) = match read_room(&mut recv).await? {
            RoomMsg::Join { version, name, color, decoders } => {
                if version != PROTOCOL_VERSION {
                    conn.close(3u32.into(), b"versao incompativel - atualize o ArcaCast");
                    bail!("versão incompatível: {version}");
                }
                let name: String = name.chars().take(24).collect();
                (name, color, decoders)
            }
            other => bail!("esperava Join, veio {other:?}"),
        };

        // Sala com senha: quem acertar entra direto (sem pedir aceitação). Quem já entrou nesta sala
        // (reconexão) não precisa digitar de novo.
        let password = self.inner.password.lock().unwrap().clone();
        if let Some(pw) = password.filter(|_| !self.inner.approved.lock().unwrap().contains(&id)) {
            if self.pw_blocked(&id) {
                conn.close(9u32.into(), b"muitas tentativas de senha - espere 10 minutos");
                return Ok(());
            }
            write_room(&mut send, &RoomMsg::PasswordRequired { wrong: false }).await?;
            match tokio::time::timeout(Duration::from_secs(30), read_room(&mut recv)).await {
                Ok(Ok(RoomMsg::Password(p))) if same_secret(p.trim(), &pw) => {
                    self.inner.pw_failures.lock().unwrap().remove(&id);
                    self.inner.approved.lock().unwrap().insert(id);
                }
                Ok(Ok(RoomMsg::Password(_))) => {
                    self.pw_failed(id);
                    tracing::info!("sala: senha incorreta de {}", id.fmt_short());
                    let _ = write_room(&mut send, &RoomMsg::PasswordRequired { wrong: true }).await;
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    conn.close(10u32.into(), b"senha incorreta");
                    return Ok(());
                }
                _ => {
                    conn.close(10u32.into(), b"senha necessaria");
                    return Ok(());
                }
            }
        }

        let needs_ok = !self.inner.approved.lock().unwrap().contains(&id)
            && match self.policy() {
                JoinPolicy::Open => false,
                JoinPolicy::ContactsOrAsk => !self.inner.contacts.lock().unwrap().contains(&id),
                JoinPolicy::AskAll => true,
            };
        if needs_ok {
            write_room(&mut send, &RoomMsg::Pending).await?;
            let (tx, rx) = oneshot::channel();
            let req = JoinRequest { id, name: name.clone(), color: color.clone() };
            self.inner.pending.lock().unwrap().insert(id, (req.clone(), tx));
            let _ = self.inner.events.send(RoomHostEvent::JoinRequest(req));
            let accepted = tokio::select! {
                r = rx => r.unwrap_or(false),
                _ = conn.closed() => false,
                _ = tokio::time::sleep(APPROVAL_TIMEOUT) => false,
            };
            if self.inner.pending.lock().unwrap().remove(&id).is_some() {
                let _ = self.inner.events.send(RoomHostEvent::JoinResolved { id });
            }
            if !accepted {
                conn.close(7u32.into(), b"o anfitriao recusou a entrada");
                return Ok(());
            }
        }
        self.inner.approved.lock().unwrap().insert(id);

        let (tx, mut rx) = mpsc::unbounded_channel();
        let part = Arc::new(Participant {
            id,
            conn: conn.clone(),
            name: name.clone(),
            color: color.clone(),
            decoders,
            stream: Mutex::new(None),
            tx,
            extra: Mutex::new(None),
        });
        if let Some(old) = self.inner.participants.lock().unwrap().insert(id, part.clone()) {
            old.conn.close(4u32.into(), b"replaced");
        }
        let _ = self.inner.events.send(RoomHostEvent::MemberJoined { id, name: name.clone() });
        self.broadcast_state();

        let mut rtt_tick = tokio::time::interval(Duration::from_secs(4));
        let mut extra_started = false;
        let res: Result<()> = async {
            loop {
                tokio::select! {
                    // Versões novas abrem um segundo stream para chat e desenhos (as antigas nunca abrem).
                    bi = conn.accept_bi(), if !extra_started => {
                        extra_started = true;
                        if let Ok((s, r)) = bi {
                            tokio::spawn(self.clone().serve_extra(part.clone(), s, r));
                        }
                    }
                    out = rx.recv() => {
                        let Some(m) = out else { break };
                        write_room(&mut send, &m).await?;
                    }
                    msg = read_room(&mut recv) => {
                        match msg? {
                            RoomMsg::SetStream(mut s) => {
                                if let Some(info) = &mut s {
                                    // Garante que um peer não falsifique o streamer_id de outro.
                                    info.streamer_id = *id.as_bytes();
                                    info.streamer_name = name.clone();
                                    info.streamer_color = color.clone();
                                    let active_others = self.active_streams_excluding(id);
                                    if active_others >= MAX_ROOM_STREAMS {
                                        write_room(&mut send, &RoomMsg::StreamRejected {
                                            reason: format!("Limite de {MAX_ROOM_STREAMS} transmissões simultâneas na sala atingido."),
                                        }).await?;
                                        continue;
                                    }
                                }
                                *part.stream.lock().unwrap() = s;
                                self.broadcast_state();
                            }
                            RoomMsg::Ping { t_us } => write_room(&mut send, &RoomMsg::Pong { t_us }).await?,
                            _ => {}
                        }
                    }
                    _ = rtt_tick.tick() => {
                        self.broadcast_state();
                    }
                    _ = conn.closed() => return Ok(()),
                }
            }
            Ok(())
        }
        .await;

        {
            let mut parts = self.inner.participants.lock().unwrap();
            if parts.get(&id).is_some_and(|p| Arc::ptr_eq(p, &part)) {
                parts.remove(&id);
                self.inner.extra.lock().unwrap().marks_off.remove(id.as_bytes());
            }
        }
        let _ = self.inner.events.send(RoomHostEvent::MemberLeft { id, name });
        self.broadcast_state();
        res
    }

    // ----- extras: chat, desenhos e pings -----

    /// Atende o stream de extras de um participante até ele sair.
    async fn serve_extra(self, part: Arc<Participant>, mut send: SendStream, mut recv: RecvStream) {
        match tokio::time::timeout(Duration::from_secs(10), read_extra(&mut recv)).await {
            Ok(Ok(Some(RoomExtra::Hello { .. }))) => {}
            _ => return,
        }
        if write_extra(&mut send, &RoomExtra::Hello { version: ROOM_EXTRA_VERSION }).await.is_err() {
            return;
        }
        let (tx, mut rx) = mpsc::unbounded_channel();
        {
            // O que já aconteceu na sala: conversa recente e quem desligou os desenhos.
            let st = self.inner.extra.lock().unwrap();
            for m in &st.chat {
                let _ = tx.send(m.clone());
            }
            for s in &st.marks_off {
                let _ = tx.send(RoomExtra::MarksAllowed { stream: *s, allowed: false });
            }
        }
        *part.extra.lock().unwrap() = Some(tx);
        self.broadcast_capable();

        let mut gates = ExtraGates::new();
        loop {
            tokio::select! {
                out = rx.recv() => {
                    let Some(m) = out else { break };
                    if write_extra(&mut send, &m).await.is_err() { break; }
                }
                msg = read_extra(&mut recv) => {
                    match msg {
                        Ok(Some(m)) => {
                            if gates.admits(&m) {
                                self.on_extra(Some(&*part), m);
                            }
                        }
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            }
        }
        *part.extra.lock().unwrap() = None;
        self.broadcast_capable();
    }

    /// Manda para todos que entendem extras, menos `except` (quem originou a mensagem).
    fn relay_extra(&self, msg: &RoomExtra, except: Option<EndpointId>) {
        for p in self.inner.participants.lock().unwrap().values() {
            if Some(p.id) == except {
                continue;
            }
            if let Some(tx) = p.extra.lock().unwrap().as_ref() {
                let _ = tx.send(msg.clone());
            }
        }
    }

    fn broadcast_capable(&self) {
        let ids = self.capable_ids().iter().map(|i| *i.as_bytes()).collect();
        let msg = RoomExtra::Capable { ids };
        self.relay_extra(&msg, None);
        let _ = self.inner.events.send(RoomHostEvent::Extra(msg));
    }

    /// Quem entende os extras agora (inclusive o anfitrião).
    pub fn capable_ids(&self) -> Vec<EndpointId> {
        let mut ids = vec![self.inner.self_id];
        for p in self.inner.participants.lock().unwrap().values() {
            if p.extra.lock().unwrap().is_some() {
                ids.push(p.id);
            }
        }
        ids
    }

    /// A transmissão de `id` está no ar nesta sala?
    fn stream_active(&self, id: &[u8; 32]) -> bool {
        if *id == *self.inner.self_id.as_bytes() {
            return self.inner.owner_stream.lock().unwrap().is_some();
        }
        EndpointId::from_bytes(id)
            .ok()
            .and_then(|e| self.inner.participants.lock().unwrap().get(&e).cloned())
            .is_some_and(|p| p.stream.lock().unwrap().is_some())
    }

    /// Mensagem extra de um participante (`Some`) ou do próprio anfitrião (`None`): confere, preenche o
    /// autor e repassa. O anfitrião não recebe de volta o que ele mesmo mandou (a interface já mostrou).
    fn on_extra(&self, from: Option<&Participant>, msg: RoomExtra) {
        let (id, name, color) = match from {
            Some(p) => (p.id, p.name.clone(), p.color.clone()),
            None => {
                let (n, c, _) = self.inner.owner_profile.lock().unwrap().clone();
                (self.inner.self_id, n, c)
            }
        };
        let out = match msg {
            RoomExtra::Chat { id: mid, text, .. } => {
                let text = clean_text(&text, MAX_CHAT_CHARS);
                if text.is_empty() {
                    return;
                }
                let m = RoomExtra::Chat { from: *id.as_bytes(), name, color, id: mid, text };
                let mut st = self.inner.extra.lock().unwrap();
                st.chat.push_back(m.clone());
                while st.chat.len() > ROOM_CHAT_HISTORY {
                    st.chat.pop_front();
                }
                m
            }
            RoomExtra::Mark { stream, mark, .. } => {
                if !self.stream_active(&stream) || self.inner.extra.lock().unwrap().marks_off.contains(&stream) {
                    return;
                }
                let ok = match &mark {
                    Mark::Stroke { points, .. } => points.len() <= MAX_MARK_POINTS,
                    Mark::Ping { .. } | Mark::Clear => true,
                };
                if !ok {
                    return;
                }
                RoomExtra::Mark { from: *id.as_bytes(), stream, mark }
            }
            RoomExtra::MarksAllowed { allowed, .. } => {
                // Só quem transmite decide sobre a própria tela.
                let stream = *id.as_bytes();
                let mut st = self.inner.extra.lock().unwrap();
                let changed = if allowed { st.marks_off.remove(&stream) } else { st.marks_off.insert(stream) };
                if !changed {
                    return;
                }
                RoomExtra::MarksAllowed { stream, allowed }
            }
            RoomExtra::Hello { .. } | RoomExtra::Capable { .. } => return,
        };
        self.relay_extra(&out, Some(id));
        if from.is_some() {
            let _ = self.inner.events.send(RoomHostEvent::Extra(out));
        }
    }

    /// O anfitrião manda chat, desenho, ping ou a escolha de permitir desenhos na própria tela.
    pub fn send_extra(&self, msg: RoomExtra) {
        if self.is_open() {
            self.on_extra(None, msg);
        }
    }

    /// Conversa da sala até agora (para a interface do anfitrião).
    pub fn chat_history(&self) -> Vec<RoomExtra> {
        self.inner.extra.lock().unwrap().chat.iter().cloned().collect()
    }

    /// Transmissões com desenhos e pings desligados.
    pub fn marks_off(&self) -> Vec<[u8; 32]> {
        self.inner.extra.lock().unwrap().marks_off.iter().copied().collect()
    }

    fn active_streams_excluding(&self, exclude: EndpointId) -> usize {
        let mut n = usize::from(self.inner.owner_stream.lock().unwrap().is_some());
        for (id, p) in self.inner.participants.lock().unwrap().iter() {
            if *id != exclude && p.stream.lock().unwrap().is_some() {
                n += 1;
            }
        }
        n
    }
}

// -----------------------------------------------------------------------------
// Cliente da Sala (quando entramos na sala de um contato)

#[derive(Debug, Clone)]
pub enum RoomClientEvent {
    Pending,
    State(RoomSnapshot),
    StreamRejected(String),
    Closed(String),
    /// O anfitrião entende chat e desenhos (versão nova).
    ExtraReady,
    Extra(RoomExtra),
}

/// Abre o stream de extras com o anfitrião. Um anfitrião antigo nunca responde ao `Hello`: aí o chat e
/// os desenhos ficam indisponíveis e nada mais muda.
async fn run_extra(
    conn: Connection,
    mut out: mpsc::UnboundedReceiver<RoomExtra>,
    ev: mpsc::UnboundedSender<RoomClientEvent>,
    ok: Arc<AtomicBool>,
) {
    let Ok((mut send, mut recv)) = conn.open_bi().await else { return };
    if write_extra(&mut send, &RoomExtra::Hello { version: ROOM_EXTRA_VERSION }).await.is_err() {
        return;
    }
    match tokio::time::timeout(Duration::from_secs(8), read_extra(&mut recv)).await {
        Ok(Ok(Some(RoomExtra::Hello { .. }))) => {}
        _ => {
            tracing::info!("sala: o anfitrião não tem chat nem desenhos (versão antiga)");
            return;
        }
    }
    ok.store(true, Ordering::Release);
    let _ = ev.send(RoomClientEvent::ExtraReady);
    loop {
        tokio::select! {
            m = out.recv() => {
                let Some(m) = m else { break };
                if write_extra(&mut send, &m).await.is_err() { break; }
            }
            msg = read_extra(&mut recv) => {
                match msg {
                    Ok(Some(RoomExtra::Hello { .. })) | Ok(None) => {}
                    Ok(Some(m)) => { let _ = ev.send(RoomClientEvent::Extra(m)); }
                    Err(_) => break,
                }
            }
        }
    }
    ok.store(false, Ordering::Release);
}

pub struct RoomClient {
    pub room_id: EndpointId,
    conn: Connection,
    tx: mpsc::UnboundedSender<RoomMsg>,
    latest: watch::Receiver<Option<RoomSnapshot>>,
    extra_tx: mpsc::UnboundedSender<RoomExtra>,
    extra_ok: Arc<AtomicBool>,
}

impl RoomClient {
    pub async fn connect(
        ep: &Endpoint,
        room_id: EndpointId,
        name: String,
        color: String,
        decoders: Vec<Codec>,
        password: Option<String>,
        mut on_pending: impl FnMut() + Send,
    ) -> Result<(Self, mpsc::UnboundedReceiver<RoomClientEvent>)> {
        let conn = tokio::time::timeout(Duration::from_secs(20), ep.connect(room_id, ALPN_ROOM))
            .await
            .map_err(|_| anyhow!("não foi possível alcançar a sala (anfitrião offline ou sem caminho de rede)"))?
            .context("conectando à sala")?;
        let (mut send, mut recv) = conn.open_bi().await?;
        write_room(&mut send, &RoomMsg::Join { version: PROTOCOL_VERSION, name, color, decoders }).await?;

        let mut first = read_room(&mut recv).await;
        if matches!(first, Ok(RoomMsg::PasswordRequired { .. })) {
            let Some(p) = password.filter(|p| !p.trim().is_empty()) else {
                conn.close(0u32.into(), b"bye");
                bail!("{ERR_PASSWORD_REQUIRED}");
            };
            write_room(&mut send, &RoomMsg::Password(p)).await?;
            first = read_room(&mut recv).await;
            if matches!(first, Ok(RoomMsg::PasswordRequired { .. })) {
                conn.close(0u32.into(), b"bye");
                bail!("{ERR_PASSWORD_WRONG}");
            }
        }
        if matches!(first, Ok(RoomMsg::Pending)) {
            on_pending();
            first = read_room(&mut recv).await;
        }
        let initial_snap = match first {
            Ok(RoomMsg::State(s)) => s,
            Ok(RoomMsg::Closed { reason }) => bail!("{reason}"),
            Ok(other) => bail!("resposta inesperada da sala: {other:?}"),
            Err(_) => {
                let reason = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await.map(close_reason);
                bail!("{}", reason.unwrap_or_else(|_| "conexão encerrada".into()));
            }
        };

        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let _ = ev_tx.send(RoomClientEvent::State(initial_snap.clone()));
        let (state_tx, state_rx) = watch::channel(Some(initial_snap));
        let (out_tx, mut out_rx) = mpsc::unbounded_channel();
        let conn2 = conn.clone();
        let (extra_tx, extra_rx) = mpsc::unbounded_channel();
        let extra_ok = Arc::new(AtomicBool::new(false));
        tokio::spawn(run_extra(conn.clone(), extra_rx, ev_tx.clone(), extra_ok.clone()));

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    out = out_rx.recv() => {
                        let Some(m) = out else { break };
                        if write_room(&mut send, &m).await.is_err() { break; }
                    }
                    msg = read_room(&mut recv) => {
                        match msg {
                            Ok(RoomMsg::State(s)) => {
                                let _ = state_tx.send(Some(s.clone()));
                                let _ = ev_tx.send(RoomClientEvent::State(s));
                            }
                            Ok(RoomMsg::StreamRejected { reason }) => {
                                let _ = ev_tx.send(RoomClientEvent::StreamRejected(reason));
                            }
                            Ok(RoomMsg::Closed { reason }) => {
                                let _ = ev_tx.send(RoomClientEvent::Closed(reason));
                                return;
                            }
                            Ok(RoomMsg::Pong { .. }) | Ok(_) => {}
                            Err(_) => break,
                        }
                    }
                }
            }
            let reason = close_reason(conn2.closed().await);
            let _ = ev_tx.send(RoomClientEvent::Closed(reason));
        });

        Ok((Self { room_id, conn, tx: out_tx, latest: state_rx, extra_tx, extra_ok }, ev_rx))
    }

    /// Chat, desenho, ping ou a escolha de permitir desenhos na nossa tela.
    pub fn send_extra(&self, msg: RoomExtra) -> Result<()> {
        if !self.extra_ok.load(Ordering::Acquire) {
            bail!("quem criou esta sala usa uma versão do ArcaCast sem chat e desenhos");
        }
        self.extra_tx.send(msg).map_err(|_| anyhow!("desconectado da sala"))
    }

    /// O anfitrião entende chat e desenhos?
    pub fn extra_ready(&self) -> bool {
        self.extra_ok.load(Ordering::Acquire)
    }

    pub fn set_stream(&self, stream: Option<RoomStreamInfo>) -> Result<()> {
        self.tx.send(RoomMsg::SetStream(stream)).map_err(|_| anyhow!("desconectado da sala"))
    }

    pub fn snapshot(&self) -> Option<RoomSnapshot> {
        self.latest.borrow().clone()
    }

    pub fn close(&self) {
        self.conn.close(0u32.into(), b"bye");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_stream(id: EndpointId, title: &str) -> RoomStreamInfo {
        RoomStreamInfo {
            streamer_id: *id.as_bytes(),
            streamer_name: "Tester".into(),
            streamer_color: "#FF5500".into(),
            title: title.into(),
            codec: Codec::H264,
            width: 1920,
            height: 1080,
            fps: 60,
            has_audio: true,
            viewers: 0,
        }
    }

    #[tokio::test]
    async fn password_room_asks_checks_and_blocks_after_failures() {
        let ep_owner = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_ROOM.to_vec()]).await;
        let ep_a = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_ROOM.to_vec()]).await;
        let ep_b = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_ROOM.to_vec()]).await;
        let (room, _ev) = RoomHost::new(ep_owner.id(), "Owner".into(), "#FF5500".into());
        room.open(JoinPolicy::AskAll);
        room.set_password(Some(" segredo ".into()));
        let (room_srv, ep_srv) = (room.clone(), ep_owner.clone());
        let srv = tokio::spawn(async move {
            while let Some(inc) = ep_srv.accept().await {
                let r = room_srv.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = inc.await {
                        let _ = r.handle_connection(conn).await;
                    }
                });
            }
        });
        let join = |ep: Endpoint, pw: Option<&str>| {
            let (owner, pw) = (ep_owner.id(), pw.map(String::from));
            async move { RoomClient::connect(&ep, owner, "A".into(), "#fff".into(), vec![Codec::H264], pw, || {}).await }
        };

        let e = join(ep_a.clone(), None).await.err().expect("sem senha não entra").to_string();
        assert_eq!(e, ERR_PASSWORD_REQUIRED);
        let e = join(ep_a.clone(), Some("errada")).await.err().expect("senha errada não entra").to_string();
        assert_eq!(e, ERR_PASSWORD_WRONG);
        // Senha certa entra direto, mesmo com "todos pedem para entrar" (espaços nas pontas não contam).
        let (client, _rx) = join(ep_a.clone(), Some("segredo ")).await.expect("senha certa entra");
        assert!(client.snapshot().unwrap().members.iter().any(|m| m.id == *ep_a.id().as_bytes()));

        // Depois de 5 erros, nem a senha certa entra (bloqueio de 10 min).
        for _ in 0..5 {
            assert!(join(ep_b.clone(), Some("x")).await.is_err());
        }
        assert!(join(ep_b.clone(), Some("segredo")).await.is_err());
        srv.abort();
    }

    /// Espera um evento que satisfaça `want` (até 3 s).
    async fn wait_for(rx: &mut mpsc::UnboundedReceiver<RoomClientEvent>, want: impl Fn(&RoomClientEvent) -> bool) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
                if want(&ev) {
                    return true;
                }
            }
        }
        false
    }

    #[tokio::test]
    async fn room_chat_and_marks_are_relayed_checked_and_respect_the_streamer() {
        let ep_owner = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_ROOM.to_vec()]).await;
        let ep_a = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_ROOM.to_vec()]).await;
        let ep_b = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_ROOM.to_vec()]).await;
        let (room, mut owner_ev) = RoomHost::new(ep_owner.id(), "Owner".into(), "#FF5500".into());
        room.open(JoinPolicy::Open);
        let (room_srv, ep_srv) = (room.clone(), ep_owner.clone());
        let srv = tokio::spawn(async move {
            while let Some(inc) = ep_srv.accept().await {
                let r = room_srv.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = inc.await {
                        let _ = r.handle_connection(conn).await;
                    }
                });
            }
        });
        let join = |ep: Endpoint, name: &str| {
            let (owner, name) = (ep_owner.id(), name.to_string());
            async move { RoomClient::connect(&ep, owner, name, "#fff".into(), vec![Codec::H264], None, || {}).await.unwrap() }
        };
        let (a, mut rx_a) = join(ep_a.clone(), "Alice").await;
        let (b, mut rx_b) = join(ep_b.clone(), "Bob").await;
        assert!(wait_for(&mut rx_a, |e| matches!(e, RoomClientEvent::ExtraReady)).await);
        assert!(wait_for(&mut rx_b, |e| matches!(e, RoomClientEvent::ExtraReady)).await);

        // Chat: o anfitrião preenche o autor (quem manda não consegue se passar por outro) e limpa o texto.
        a.send_extra(RoomExtra::Chat { from: [9; 32], name: "Falso".into(), color: String::new(), id: 1, text: " oi\u{202E} ".into() })
            .unwrap();
        let a_id = *ep_a.id().as_bytes();
        assert!(wait_for(&mut rx_b, |e| matches!(e, RoomClientEvent::Extra(RoomExtra::Chat { from, name, text, .. })
            if *from == a_id && name == "Alice" && text == "oi")).await);
        let mut owner_got = false;
        while let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(500), owner_ev.recv()).await {
            if matches!(ev, RoomHostEvent::Extra(RoomExtra::Chat { from, .. }) if from == a_id) {
                owner_got = true;
                break;
            }
        }
        assert!(owner_got, "o anfitrião também vê a mensagem");
        assert_eq!(room.chat_history().len(), 1);

        // Desenho só vale numa transmissão no ar.
        let owner_stream = *ep_owner.id().as_bytes();
        let ping = || RoomExtra::Mark { from: [0; 32], stream: owner_stream, mark: Mark::Ping { x: 100, y: 200 } };
        a.send_extra(ping()).unwrap();
        assert!(!wait_for(&mut rx_b, |e| matches!(e, RoomClientEvent::Extra(RoomExtra::Mark { .. }))).await);
        room.set_owner_stream(Some(dummy_stream(ep_owner.id(), "Tela"))).unwrap();
        a.send_extra(ping()).unwrap();
        assert!(wait_for(&mut rx_b, |e| matches!(e, RoomClientEvent::Extra(RoomExtra::Mark { from, .. }) if *from == a_id)).await);

        // Quem transmite desliga: o aviso chega a todos e os desenhos param de passar.
        room.send_extra(RoomExtra::MarksAllowed { stream: [0; 32], allowed: false });
        assert!(wait_for(&mut rx_a, |e| matches!(e, RoomClientEvent::Extra(RoomExtra::MarksAllowed { allowed: false, stream })
            if *stream == owner_stream)).await);
        a.send_extra(ping()).unwrap();
        assert!(!wait_for(&mut rx_b, |e| matches!(e, RoomClientEvent::Extra(RoomExtra::Mark { .. }))).await);

        a.close();
        b.close();
        room.close("fim");
        srv.abort();
    }

    /// Anfitrião como na 1.2.0: aceita só o stream de controle e nunca o de extras. O participante novo
    /// precisa seguir na sala normalmente (só sem chat e desenhos).
    #[tokio::test]
    async fn new_participant_still_works_with_an_old_host() {
        let ep_owner = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_ROOM.to_vec()]).await;
        let ep_a = crate::bind_online(iroh::SecretKey::generate(), vec![ALPN_ROOM.to_vec()]).await;
        let snap = RoomSnapshot { room_id: *ep_owner.id().as_bytes(), owner_name: "Velho".into(), members: vec![], streams: vec![], common_codecs: vec![Codec::H264] };
        let (got_tx, mut got_rx) = mpsc::unbounded_channel();
        let ep_srv = ep_owner.clone();
        let srv = tokio::spawn(async move {
            let conn = ep_srv.accept().await.unwrap().await.unwrap();
            let (mut send, mut recv) = conn.accept_bi().await.unwrap();
            assert!(matches!(read_room(&mut recv).await.unwrap(), RoomMsg::Join { .. }));
            write_room(&mut send, &RoomMsg::State(snap.clone())).await.unwrap();
            while let Ok(m) = read_room(&mut recv).await {
                let _ = got_tx.send(m);
            }
            drop(conn);
        });
        let (client, _rx) = RoomClient::connect(&ep_a, ep_owner.id(), "A".into(), "#fff".into(), vec![Codec::H264], None, || {})
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(!client.extra_ready());
        assert!(client.send_extra(RoomExtra::Chat { from: [0; 32], name: String::new(), color: String::new(), id: 1, text: "oi".into() }).is_err());
        // O controle da sala continua passando depois do stream de extras sem resposta.
        client.set_stream(None).unwrap();
        let m = tokio::time::timeout(Duration::from_secs(3), got_rx.recv()).await.unwrap().unwrap();
        assert_eq!(m, RoomMsg::SetStream(None));
        client.close();
        srv.abort();
    }

    #[tokio::test]
    async fn shared_room_supports_two_concurrent_streams_and_rejects_third() {
        let k_owner = iroh::SecretKey::generate();
        let k_a = iroh::SecretKey::generate();
        let k_b = iroh::SecretKey::generate();

        let ep_owner = crate::bind_online(k_owner, vec![ALPN_ROOM.to_vec()]).await;
        let ep_a = crate::bind_online(k_a, vec![ALPN_ROOM.to_vec()]).await;
        let ep_b = crate::bind_online(k_b, vec![ALPN_ROOM.to_vec()]).await;

        let (room, _ev) = RoomHost::new(ep_owner.id(), "Owner".into(), "#FF5500".into());
        room.open(JoinPolicy::Open);

        let room_srv = room.clone();
        let ep_srv = ep_owner.clone();
        let srv = tokio::spawn(async move {
            while let Some(inc) = ep_srv.accept().await {
                let r = room_srv.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = inc.await {
                        let _ = r.handle_connection(conn).await;
                    }
                });
            }
        });

        let (client_a, _rx_a) = RoomClient::connect(
            &ep_a,
            ep_owner.id(),
            "Alice".into(),
            "#6EA8FE".into(),
            vec![Codec::H264, Codec::Av1],
            None,
            || {},
        )
        .await
        .unwrap();
        let (client_b, mut rx_b) = RoomClient::connect(
            &ep_b,
            ep_owner.id(),
            "Bob".into(),
            "#7EE0B5".into(),
            vec![Codec::H264], // Sem AV1/HEVC -> interseção deve ser só H.264!
            None,
            || {},
        )
        .await
        .unwrap();

        // 1ª transmissão: Owner
        room.set_owner_stream(Some(dummy_stream(ep_owner.id(), "Tela 1"))).unwrap();
        // 2ª transmissão simultânea: Alice
        client_a.set_stream(Some(dummy_stream(ep_a.id(), "Tela 2"))).unwrap();
        tokio::time::sleep(Duration::from_millis(120)).await;

        let snap = room.snapshot();
        assert_eq!(snap.members.len(), 3);
        assert_eq!(snap.streams.len(), 2);
        assert_eq!(snap.common_codecs, vec![Codec::H264]);

        // 3ª transmissão simultânea (Bob) deve ser rejeitada pelo limite MAX_ROOM_STREAMS = 2!
        client_b.set_stream(Some(dummy_stream(ep_b.id(), "Tela 3"))).unwrap();
        let mut rejected = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(200), rx_b.recv()).await {
                if matches!(ev, RoomClientEvent::StreamRejected(_)) {
                    rejected = true;
                    break;
                }
            }
        }
        assert!(rejected, "esperava StreamRejected na 3ª transmissão simultânea");
        assert_eq!(room.snapshot().streams.len(), 2);

        client_a.close();
        client_b.close();
        room.close("fim");
        srv.abort();
        ep_owner.close().await;
        ep_a.close().await;
        ep_b.close().await;
    }
}
