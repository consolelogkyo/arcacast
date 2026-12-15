//! Presença sem servidor: cada contato mantém uma conexão de controle leve.
//!
//! - Ao abrir, discamos para todos os contatos; quem estiver online fica sabendo na hora.
//! - Os dois lados podem discar; vale "online" enquanto houver qualquer conexão viva.
//! - Conexões de quem não é contato viram um evento `Unknown` (pedido de amizade) e são fechadas com
//!   o motivo `NOT_CONTACT`. Quem discou fica sabendo que o pedido chegou e está aguardando resposta
//!   (`PeerState::awaiting`); quando o outro aceita (adiciona de volta), a conexão seguinte vinga.
//! - Mudanças de status (online / ao vivo) são enviadas a todos os contatos conectados.
//! - Mensagens vão pela mesma conexão (QUIC, criptografada de ponta a ponta com a chave de cada um) e só
//!   entre quem se tem como contato nos dois lados. O conteúdo nunca vai para o log.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use arca_proto::{
    clean_text, Availability, Peer, PeerProfile, PeerStatus, ALPN_CTRL, MAX_CHAT_CHARS, MAX_CONTROL, PRESENCE_VERSION,
};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointId};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
pub enum PresenceEvent {
    /// Estado de um contato mudou (online/offline/perfil/status).
    Changed { id: EndpointId, state: PeerState },
    /// Alguém que não é contato se conectou (provavelmente nos adicionou).
    /// `request` identifica o pedido (`None` = versão do ArcaCast que não manda).
    Unknown { id: EndpointId, profile: PeerProfile, request: Option<u64> },
    /// Mensagem recebida de um contato.
    Chat { id: EndpointId, text: String },
}

#[derive(Debug, Clone, Default)]
pub struct PeerState {
    /// Aparece como online (conectado e sem ter escolhido "Offline").
    pub online: bool,
    /// Há conexão viva, mesmo que a pessoa prefira aparecer offline.
    pub connected: bool,
    /// Status escolhido pela pessoa; `None` = versão do ArcaCast sem status nem mensagens.
    pub availability: Option<Availability>,
    pub direct: bool,
    pub profile: Option<PeerProfile>,
    pub status: Option<PeerStatus>,
    /// Está online, mas ainda não nos adicionou: nosso pedido de amizade aguarda resposta.
    pub awaiting: bool,
    /// Último pedido de amizade que a pessoa nos mandou.
    pub request: Option<u64>,
}

/// Motivo de fechamento quando quem discou não está nos nossos contatos.
const NOT_CONTACT: &[u8] = b"not a contact";

fn closed_as_not_contact(e: &iroh::endpoint::ConnectionError) -> bool {
    matches!(e, iroh::endpoint::ConnectionError::ApplicationClosed(c) if c.reason.as_ref() == NOT_CONTACT)
}

/// Mensagens que um contato pode mandar de uma vez, e quantas por segundo depois disso.
const CHAT_BURST: f64 = 15.0;
const CHAT_PER_SEC: f64 = 2.0;
/// Espera pela confirmação de entrega.
const CHAT_ACK_WAIT: Duration = Duration::from_secs(6);
/// Espera pela identificação do pedido de quem não é contato (chega uma ida e volta depois do Hello).
const REQUEST_WAIT: Duration = Duration::from_secs(3);

/// Controle de mensagens recebidas de um contato: limite de ritmo e ids já vistos.
struct ChatGate {
    tokens: f64,
    at: Instant,
    seen: VecDeque<u64>,
}

enum Gate {
    Accept,
    Duplicate,
    Flood,
}

impl ChatGate {
    fn new() -> Self {
        Self { tokens: CHAT_BURST, at: Instant::now(), seen: VecDeque::new() }
    }

    fn check(&mut self, id: u64) -> Gate {
        if self.seen.contains(&id) {
            return Gate::Duplicate;
        }
        self.tokens = (self.tokens + self.at.elapsed().as_secs_f64() * CHAT_PER_SEC).min(CHAT_BURST);
        self.at = Instant::now();
        if self.tokens < 1.0 {
            return Gate::Flood;
        }
        self.tokens -= 1.0;
        self.seen.push_back(id);
        if self.seen.len() > 64 {
            self.seen.pop_front();
        }
        Gate::Accept
    }
}

/// Conexão viva com um contato que entende status e mensagens.
struct Link {
    key: u64,
    tx: mpsc::UnboundedSender<Peer>,
}

fn clean_profile(p: PeerProfile) -> PeerProfile {
    PeerProfile { nick: clean_text(&p.nick, 40).replace('\n', " "), color: clean_text(&p.color, 40) }
}

struct Inner {
    ep: Endpoint,
    me: Mutex<(PeerProfile, PeerStatus)>,
    availability: Mutex<Availability>,
    links: Mutex<HashMap<EndpointId, Vec<Link>>>,
    /// Mensagens enviadas esperando confirmação.
    acks: Mutex<HashMap<(EndpointId, u64), oneshot::Sender<()>>>,
    gates: Mutex<HashMap<EndpointId, ChatGate>>,
    next_link: AtomicU64,
    contacts: Mutex<HashSet<EndpointId>>,
    peers: Mutex<HashMap<EndpointId, PeerState>>,
    /// Quantas conexões vivas por contato.
    live: Mutex<HashMap<EndpointId, usize>>,
    dialers: Mutex<HashMap<EndpointId, JoinHandle<()>>>,
    /// Identificação do nosso pedido de amizade a cada contato.
    requests: Mutex<HashMap<EndpointId, u64>>,
    /// Mensagens de saída para todas as conexões abertas.
    outbound: broadcast::Sender<Peer>,
    events: mpsc::UnboundedSender<PresenceEvent>,
    /// Runtime onde as tarefas de discagem rodam (set_contacts pode ser chamado de fora dele).
    rt: tokio::runtime::Handle,
}

#[derive(Clone)]
pub struct Presence {
    inner: Arc<Inner>,
}

async fn read_msg(recv: &mut RecvStream) -> Result<Peer> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_CONTROL {
        bail!("mensagem grande demais");
    }
    let mut body = vec![0u8; len];
    recv.read_exact(&mut body).await?;
    Peer::decode(&body)
}

async fn write_msg(send: &mut SendStream, m: &Peer) -> Result<()> {
    send.write_all(&m.encode()?).await?;
    Ok(())
}

impl Presence {
    /// Precisa ser chamado dentro de um runtime tokio.
    pub fn new(ep: Endpoint, profile: PeerProfile) -> (Self, mpsc::UnboundedReceiver<PresenceEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let (outbound, _) = broadcast::channel(32);
        let inner = Arc::new(Inner {
            ep,
            me: Mutex::new((profile, PeerStatus::Online)),
            availability: Mutex::default(),
            links: Mutex::default(),
            acks: Mutex::default(),
            gates: Mutex::default(),
            next_link: AtomicU64::new(0),
            contacts: Mutex::new(HashSet::new()),
            peers: Mutex::new(HashMap::new()),
            live: Mutex::new(HashMap::new()),
            dialers: Mutex::new(HashMap::new()),
            requests: Mutex::default(),
            outbound,
            events: tx,
            rt: tokio::runtime::Handle::current(),
        });
        (Self { inner }, rx)
    }

    pub fn snapshot(&self) -> HashMap<EndpointId, PeerState> {
        self.inner.peers.lock().unwrap().clone()
    }

    pub fn set_profile(&self, profile: PeerProfile) {
        self.inner.me.lock().unwrap().0 = profile.clone();
        let _ = self.inner.outbound.send(Peer::Profile(profile));
    }

    pub fn set_status(&self, status: PeerStatus) {
        let changed = {
            let mut me = self.inner.me.lock().unwrap();
            let changed = me.1 != status;
            me.1 = status.clone();
            changed
        };
        if changed {
            let _ = self.inner.outbound.send(Peer::Status(status));
        }
    }

    /// Status que os contatos veem. Versões antigas do ArcaCast não recebem nada.
    pub fn set_availability(&self, a: Availability) {
        if std::mem::replace(&mut *self.inner.availability.lock().unwrap(), a) == a {
            return;
        }
        for link in self.inner.links.lock().unwrap().values().flatten() {
            let _ = link.tx.send(Peer::Availability(a));
        }
    }

    /// Manda uma mensagem e espera a confirmação de que chegou. Só para contatos online que também nos
    /// têm como contato (sem isso a conexão de presença nem existe).
    pub async fn send_chat(&self, to: EndpointId, text: &str) -> Result<()> {
        let text = clean_text(text, MAX_CHAT_CHARS);
        if text.is_empty() {
            bail!("a mensagem está vazia");
        }
        if !self.inner.contacts.lock().unwrap().contains(&to) {
            bail!("essa pessoa não está nos seus contatos");
        }
        let state = self.inner.peers.lock().unwrap().get(&to).cloned().unwrap_or_default();
        if !state.online {
            bail!("essa pessoa está offline agora");
        }
        if state.availability.is_none() {
            bail!("essa pessoa ainda usa uma versão do ArcaCast sem mensagens");
        }
        // Aleatório: quem reinicia o app não repete ids que o outro lado ainda lembra.
        let id = u64::from_le_bytes(iroh::SecretKey::generate().to_bytes()[..8].try_into().unwrap());
        // Pode haver duas conexões com a mesma pessoa; se uma estiver morrendo, tenta a outra.
        let txs: Vec<_> = self.inner.links.lock().unwrap().get(&to).into_iter().flatten().map(|l| l.tx.clone()).collect();
        for tx in txs {
            let (ack, done) = oneshot::channel();
            self.inner.acks.lock().unwrap().insert((to, id), ack);
            let sent = tx.send(Peer::Chat { id, text: text.clone() }).is_ok();
            if sent && matches!(tokio::time::timeout(CHAT_ACK_WAIT, done).await, Ok(Ok(()))) {
                return Ok(());
            }
            self.inner.acks.lock().unwrap().remove(&(to, id));
        }
        bail!("a mensagem não chegou; tente de novo")
    }

    /// Faz um pedido de amizade (de novo, se já houve um): disca na hora, sem esperar a próxima tentativa.
    /// Chame depois de `set_contacts`.
    pub fn request_contact(&self, id: EndpointId, request: u64) {
        self.inner.requests.lock().unwrap().insert(id, request);
        if let Some(h) = self.inner.dialers.lock().unwrap().get_mut(&id) {
            h.abort();
            let me = self.clone();
            *h = self.inner.rt.spawn(async move { me.dial_loop(id).await });
        }
    }

    /// Pedidos já feitos (guardados entre uma abertura e outra do app).
    pub fn set_requests(&self, ids: impl IntoIterator<Item = (EndpointId, u64)>) {
        self.inner.requests.lock().unwrap().extend(ids);
    }

    /// Define a lista de contatos; disca para os novos e para de discar para os removidos.
    pub fn set_contacts(&self, ids: impl IntoIterator<Item = EndpointId>) {
        let new: HashSet<_> = ids.into_iter().filter(|id| *id != self.inner.ep.id()).collect();
        let mut dialers = self.inner.dialers.lock().unwrap();
        dialers.retain(|id, h| {
            let keep = new.contains(id);
            if !keep {
                h.abort();
            }
            keep
        });
        for id in &new {
            if !dialers.contains_key(id) {
                let me = self.clone();
                let id = *id;
                dialers.insert(id, self.inner.rt.spawn(async move { me.dial_loop(id).await }));
            }
        }
        self.inner.peers.lock().unwrap().retain(|id, _| new.contains(id));
        *self.inner.contacts.lock().unwrap() = new;
    }

    async fn dial_loop(self, id: EndpointId) {
        let mut backoff = Duration::from_secs(3);
        loop {
            match tokio::time::timeout(Duration::from_secs(20), self.inner.ep.connect(id, ALPN_CTRL)).await {
                Ok(Ok(conn)) => {
                    backoff = Duration::from_secs(3);
                    if let Err(e) = self.run_conn(conn, true).await {
                        tracing::debug!(peer = %id.fmt_short(), "presença: {e:#}");
                    }
                }
                Ok(Err(e)) => tracing::debug!(peer = %id.fmt_short(), "presença: sem conexão: {e:#}"),
                Err(_) => tracing::debug!(peer = %id.fmt_short(), "presença: timeout"),
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(20));
        }
    }

    /// Atende uma conexão de presença recebida.
    pub async fn handle_incoming(&self, conn: Connection) -> Result<()> {
        self.run_conn(conn, false).await
    }

    async fn run_conn(&self, conn: Connection, outgoing: bool) -> Result<()> {
        let id = conn.remote_id();
        let (mut send, mut recv) = if outgoing { conn.open_bi().await? } else { conn.accept_bi().await? };
        let (profile, status) = self.inner.me.lock().unwrap().clone();
        write_msg(&mut send, &Peer::Hello { version: PRESENCE_VERSION, profile, status }).await?;
        let (social, their_profile, their_status) = match read_msg(&mut recv).await? {
            Peer::Hello { version, profile, status } => (version >= PRESENCE_VERSION, clean_profile(profile), status),
            _ => bail!("esperava Hello"),
        };
        if !self.is_contact(&id) {
            if !outgoing {
                let request = match social {
                    true => match tokio::time::timeout(REQUEST_WAIT, read_msg(&mut recv)).await {
                        Ok(Ok(Peer::FriendRequest { id })) => Some(id),
                        _ => None,
                    },
                    false => None,
                };
                let _ = self.inner.events.send(PresenceEvent::Unknown { id, profile: their_profile, request });
            }
            conn.close(0u32.into(), NOT_CONTACT);
            return Ok(());
        }
        if outgoing {
            if social {
                let request = self.inner.requests.lock().unwrap().get(&id).copied().unwrap_or_default();
                // Se falhar, a conexão já foi fechada do outro lado: o motivo é visto logo abaixo.
                let _ = write_msg(&mut send, &Peer::FriendRequest { id: request }).await;
            }
            // Se o outro lado não nos tem como contato, ele fecha logo após o Hello. Espera um instante
            // para não piscar "online" e marca o pedido como entregue/aguardando.
            if let Ok(e) = tokio::time::timeout(Duration::from_millis(400), conn.closed()).await {
                if closed_as_not_contact(&e) {
                    self.update(id, |s| {
                        s.online = false;
                        s.awaiting = true;
                        s.profile = Some(their_profile);
                    });
                }
                return Ok(());
            }
        }
        *self.inner.live.lock().unwrap().entry(id).or_default() += 1;
        let (tx, mut mine) = mpsc::unbounded_channel::<Peer>();
        let key = self.inner.next_link.fetch_add(1, Ordering::Relaxed);
        if social {
            let _ = tx.send(Peer::Availability(*self.inner.availability.lock().unwrap()));
            self.inner.links.lock().unwrap().entry(id).or_default().push(Link { key, tx: tx.clone() });
        }
        let direct = crate::is_direct(&conn);
        self.update(id, |s| {
            s.connected = true;
            // Quem tem status manda o dele em seguida; até lá não pisca "online" quem escolheu "Offline".
            s.online = !social || s.online;
            s.awaiting = false;
            s.direct = direct;
            s.profile = Some(their_profile);
            s.status = Some(their_status);
        });

        // Leitura e escrita em laços separados: `read_msg` não pode ser cancelada no meio de uma mensagem.
        let reader = async {
            loop {
                let m = read_msg(&mut recv).await?;
                // Removido dos contatos com a conexão aberta: nada mais dele é aceito.
                if !self.is_contact(&id) {
                    conn.close(0u32.into(), NOT_CONTACT);
                    return Ok(());
                }
                match m {
                    Peer::Profile(p) => self.update(id, |s| s.profile = Some(clean_profile(p))),
                    Peer::Status(st) => self.update(id, |s| s.status = Some(st)),
                    Peer::Availability(a) => self.update(id, |s| {
                        s.availability = Some(a);
                        s.online = a != Availability::Offline;
                    }),
                    Peer::Chat { id: msg, text } => {
                        let gate = self.inner.gates.lock().unwrap().entry(id).or_insert_with(ChatGate::new).check(msg);
                        match gate {
                            Gate::Flood => continue,
                            Gate::Duplicate => {}
                            Gate::Accept => {
                                let text = clean_text(&text, MAX_CHAT_CHARS);
                                if !text.is_empty() {
                                    let _ = self.inner.events.send(PresenceEvent::Chat { id, text });
                                }
                            }
                        }
                        let _ = tx.send(Peer::ChatAck { id: msg });
                    }
                    Peer::ChatAck { id: msg } => {
                        if let Some(done) = self.inner.acks.lock().unwrap().remove(&(id, msg)) {
                            let _ = done.send(());
                        }
                    }
                    Peer::FriendRequest { id: req } => self.update(id, |s| s.request = Some(req)),
                    Peer::Hello { .. } => {}
                }
            }
        };
        let mut out = self.inner.outbound.subscribe();
        let mut last_direct = direct;
        let writer = async {
            let mut tick = tokio::time::interval(Duration::from_secs(3));
            loop {
                tokio::select! {
                    m = out.recv() => {
                        if let Ok(m) = m { write_msg(&mut send, &m).await?; }
                    }
                    Some(m) = mine.recv() => write_msg(&mut send, &m).await?,
                    _ = tick.tick() => {
                        if !self.is_contact(&id) {
                            conn.close(0u32.into(), NOT_CONTACT);
                            return Ok(());
                        }
                        // Atualiza quando o hole punching promover a conexão do relay para UDP direto.
                        let dir = crate::is_direct(&conn);
                        if dir != last_direct {
                            last_direct = dir;
                            self.update(id, |s| s.direct = dir);
                        }
                    }
                }
            }
        };
        let result: Result<()> = tokio::select! {
            r = reader => r,
            r = writer => r,
            _ = conn.closed() => Ok(()),
        };

        if let Some(links) = self.inner.links.lock().unwrap().get_mut(&id) {
            links.retain(|l| l.key != key);
        }
        let remaining = {
            let mut live = self.inner.live.lock().unwrap();
            let n = live.entry(id).or_default();
            *n = n.saturating_sub(1);
            *n
        };
        // Com ping alto, a recusa só chega depois da espera curta lá de cima.
        let refused = outgoing && conn.close_reason().is_some_and(|e| closed_as_not_contact(&e));
        if remaining == 0 {
            self.update(id, |s| {
                s.awaiting |= refused;
                s.online = false;
                s.connected = false;
                s.status = None;
                s.availability = None;
            });
        }
        result
    }

    fn is_contact(&self, id: &EndpointId) -> bool {
        self.inner.contacts.lock().unwrap().contains(id)
    }

    fn update(&self, id: EndpointId, f: impl FnOnce(&mut PeerState)) {
        if !self.is_contact(&id) {
            return;
        }
        let state = {
            let mut peers = self.inner.peers.lock().unwrap();
            let s = peers.entry(id).or_default();
            f(s);
            s.clone()
        };
        let _ = self.inner.events.send(PresenceEvent::Changed { id, state });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    struct Node {
        id: EndpointId,
        p: Presence,
        ev: mpsc::UnboundedReceiver<PresenceEvent>,
    }

    async fn node(nick: &str) -> Node {
        let ep = crate::bind_online(SecretKey::generate(), vec![ALPN_CTRL.to_vec()]).await;
        let (p, ev) = Presence::new(ep.clone(), PeerProfile { nick: nick.into(), color: "#fff".into() });
        let (id, p2) = (ep.id(), p.clone());
        tokio::spawn(async move {
            while let Some(inc) = ep.accept().await {
                let p = p2.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = inc.await {
                        let _ = p.handle_incoming(conn).await;
                    }
                });
            }
        });
        Node { id, p, ev }
    }

    async fn until(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..200 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("não aconteceu: {what}");
    }

    fn state(n: &Node, id: EndpointId) -> PeerState {
        n.p.snapshot().get(&id).cloned().unwrap_or_default()
    }

    /// Mensagens recebidas até agora.
    fn inbox(n: &mut Node) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(e) = n.ev.try_recv() {
            if let PresenceEvent::Chat { text, .. } = e {
                out.push(text);
            }
        }
        out
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn status_and_chat_only_between_mutual_contacts() {
        let (mut a, mut b, mut c) = (node("a").await, node("b").await, node("c").await);
        a.p.set_contacts([b.id]);
        b.p.set_contacts([a.id]);
        // `c` adicionou `a`, mas `a` não adicionou `c`.
        c.p.set_contacts([a.id]);
        until("a e b online", || state(&a, b.id).online && state(&b, a.id).online).await;

        a.p.send_chat(b.id, "oi \u{202E}tudo bem?\u{7}").await.unwrap();
        assert_eq!(inbox(&mut b), ["oi tudo bem?"]);
        b.p.send_chat(a.id, "tudo").await.unwrap();
        assert_eq!(inbox(&mut a), ["tudo"]);

        assert!(c.p.send_chat(a.id, "deixa eu entrar").await.is_err());
        assert!(a.p.send_chat(c.id, "quem é?").await.is_err());
        assert!(a.p.send_chat(b.id, "  \n ").await.is_err());
        assert!(inbox(&mut a).is_empty() && inbox(&mut c).is_empty());

        a.p.set_availability(Availability::Busy);
        until("a ocupado", || state(&b, a.id).availability == Some(Availability::Busy)).await;
        a.p.set_availability(Availability::Offline);
        until("a invisível", || !state(&b, a.id).online).await;
        assert!(state(&b, a.id).connected);

        // Removido com a conexão ainda aberta: nada mais chega.
        a.p.set_availability(Availability::Online);
        until("a de volta", || state(&b, a.id).online).await;
        inbox(&mut b);
        b.p.set_contacts([]);
        assert!(a.p.send_chat(b.id, "ainda dá?").await.is_err());
        assert!(inbox(&mut b).is_empty());
    }

    /// Espera o próximo pedido de amizade e devolve a identificação dele.
    async fn next_request(n: &mut Node) -> Option<u64> {
        loop {
            match tokio::time::timeout(Duration::from_secs(15), n.ev.recv()).await.expect("pedido não chegou") {
                Some(PresenceEvent::Unknown { request, .. }) => return request,
                _ => continue,
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn friend_request_keeps_its_id_until_asked_again() {
        let (a, mut b) = (node("a").await, node("b").await);
        a.p.set_contacts([b.id]);
        a.p.request_contact(b.id, 1);
        // A discagem automática repete o mesmo pedido…
        while next_request(&mut b).await != Some(1) {}
        assert_eq!(next_request(&mut b).await, Some(1));
        until("a aguardando", || state(&a, b.id).awaiting).await;
        assert!(!state(&a, b.id).online);
        // …e pedir de novo chega como um pedido diferente.
        a.p.request_contact(b.id, 2);
        while next_request(&mut b).await != Some(2) {}
        // Aceito: os dois online.
        b.p.set_contacts([a.id]);
        until("a e b online", || state(&a, b.id).online && state(&b, a.id).online).await;
        assert!(!state(&a, b.id).awaiting);
    }

    #[test]
    fn chat_gate_limits_rate_and_drops_repeats() {
        let mut g = ChatGate::new();
        assert!(matches!(g.check(1), Gate::Accept));
        assert!(matches!(g.check(1), Gate::Duplicate));
        let accepted = (2..100).filter(|&i| matches!(g.check(i), Gate::Accept)).count();
        assert!(accepted <= CHAT_BURST as usize, "{accepted}");
    }
}
