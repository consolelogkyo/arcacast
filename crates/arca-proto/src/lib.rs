//! Protocolo de fio do ArcaCast v5 (versionado). Independente de plataforma e de transporte.
//!
//! - Mídia (`arcacast/media/3`): controle bidirecional + 1 stream QUIC por quadro de vídeo + datagramas Opus.
//! - Sala (`arcacast/room/1`): sala compartilhada estilo Discord com lista de membros, aprovação e até 2 streams simultâneos.
//! - Presença (`arcacast/ctrl/2`): status leve entre contatos (online / em sala / ao vivo).

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

/// v5: camada intermediária `LAYER_MEDIUM` (720p). Uma v4 não sabe o que é a camada 2.
pub const PROTOCOL_VERSION: u16 = 5;
pub const ALPN_MEDIA: &[u8] = b"arcacast/media/3";
pub const ALPN_CTRL: &[u8] = b"arcacast/ctrl/2";
pub const ALPN_ROOM: &[u8] = b"arcacast/room/1";

/// Limite de transmissões simultâneas dentro de uma mesma sala.
pub const MAX_ROOM_STREAMS: usize = 2;

/// Camadas de vídeo: a original, uma econômica (480p, ≤30 fps) e uma intermediária (720p), as duas
/// últimas geradas sob demanda. Os números não seguem a ordem de qualidade (a 720p veio depois).
pub const LAYER_ORIGINAL: u8 = 0;
pub const LAYER_ECONOMY: u8 = 1;
pub const LAYER_MEDIUM: u8 = 2;
/// Quantidade de camadas (tamanho dos vetores indexados por camada).
pub const LAYER_COUNT: usize = 3;

/// Índice seguro de uma camada vinda da rede (valor desconhecido vira a econômica).
pub fn layer_index(layer: u8) -> usize {
    if (layer as usize) < LAYER_COUNT { layer as usize } else { LAYER_ECONOMY as usize }
}

/// Camada de um valor recebido da rede, limitada às conhecidas.
pub fn clamp_layer(layer: u8) -> u8 {
    layer_index(layer) as u8
}

/// Quem está assistindo uma transmissão (para a árvore de redistribuição e telemetria).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub id: [u8; 32],
    pub name: String,
    pub color: String,
    /// Por quem ele recebe (None = direto do streamer).
    pub via: Option<[u8; 32]>,
    pub layer: u8,
    pub direct_path: bool,
    pub rtt_ms: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Codec {
    H264,
    Hevc,
    Av1,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoInfo {
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub encoder: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioInfo {
    pub sample_rate: u32,
    pub channels: u8,
    pub bitrate_kbps: u32,
    /// Nomes das fontes de áudio (para a UI).
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Control {
    /// Espectador -> host/repassador, primeira mensagem.
    /// `origin`: EndpointId de quem origina a transmissão (permite rotear múltiplos relays no mesmo nó).
    Hello {
        version: u16,
        origin: [u8; 32],
        name: String,
        color: String,
        decoders: Vec<Codec>,
        relay_slots: u8,
        layer: u8,
    },
    /// Host -> espectador: lotado ou sem caminho direto P2P (CGNAT) — tente estes pares como ponte.
    Redirect { candidates: Vec<[u8; 32]> },
    /// Host -> espectador: pedido recebido, aguardando aprovação.
    Pending,
    /// Desce pela árvore: quem está assistindo e quem está autorizado (para os repassadores).
    Roster { members: Vec<Member>, open: bool, allowed: Vec<[u8; 32]>, banned: Vec<[u8; 32]> },
    /// Sobe pela árvore: quem está recebendo através deste espectador (e abaixo dele).
    Subtree { members: Vec<Member> },
    /// Host -> espectador. Reenviado quando o formato muda.
    StreamInfo { video: Option<VideoInfo>, audio: Option<AudioInfo>, title: String },
    /// Espectador -> host: troca a camada recebida (LAYER_ORIGINAL / LAYER_MEDIUM / LAYER_ECONOMY) sem reconectar.
    SetLayer { layer: u8 },
    /// Espectador -> host: perdeu referência, precisa de um keyframe.
    RequestKeyframe,
    /// Espectador -> host, a cada ~1 s: base para o controle adaptativo de taxa (ABR).
    ReceiverReport {
        received_kbps: u32,
        video_frames: u32,
        late_frames: u32,
        audio_lost: u32,
        audio_recv: u32,
    },
    /// Host -> espectador: a transmissão acabou.
    Ended { reason: String },
    /// Qualquer lado: medição de RTT na camada de aplicação.
    Ping { t_us: u64 },
    Pong { t_us: u64 },
    /// Host -> espectador: o host trocou a camada deste espectador. `auto = true` quando foi o ABR
    /// (conexão do espectador não aguentava a original); a UI avisa e deixa voltar manualmente.
    /// (Variante nova sempre no FIM do enum: postcard usa o índice da variante.)
    LayerChanged { layer: u8, auto: bool },
}

/// Maior mensagem de controle aceita (proteção contra lixo).
pub const MAX_CONTROL: usize = 64 * 1024;

fn encode_framed<T: Serialize>(msg: &T) -> Result<Vec<u8>> {
    let body = postcard::to_stdvec(msg)?;
    let mut out = Vec::with_capacity(body.len() + 4);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

impl Control {
    pub fn encode(&self) -> Result<Vec<u8>> {
        encode_framed(self)
    }

    pub fn decode(body: &[u8]) -> Result<Self> {
        Ok(postcard::from_bytes(body)?)
    }
}

// -----------------------------------------------------------------------------
// Sala Compartilhada Multi-Streamer (`ALPN_ROOM`)

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomMemberInfo {
    pub id: [u8; 32],
    pub name: String,
    pub color: String,
    pub is_owner: bool,
    pub direct: bool,
    pub rtt_ms: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomStreamInfo {
    pub streamer_id: [u8; 32],
    pub streamer_name: String,
    pub streamer_color: String,
    pub title: String,
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub has_audio: bool,
    pub viewers: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoomSnapshot {
    pub room_id: [u8; 32],
    pub owner_name: String,
    pub members: Vec<RoomMemberInfo>,
    pub streams: Vec<RoomStreamInfo>,
    /// Interseção de codecs suportados por todos na sala (garante compatibilidade automática).
    pub common_codecs: Vec<Codec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RoomMsg {
    /// Participante -> Anfitrião da sala ao conectar.
    Join { version: u16, name: String, color: String, decoders: Vec<Codec> },
    /// Anfitrião -> Participante: aguardando aceitação.
    Pending,
    /// Anfitrião -> Todos na sala: estado completo atualizado.
    State(RoomSnapshot),
    /// Participante -> Anfitrião: inicia/atualiza sua transmissão na sala, ou `None` ao parar de transmitir.
    SetStream(Option<RoomStreamInfo>),
    /// Anfitrião -> Participante: limite de transmissões simultâneas atingido (máx. 2).
    StreamRejected { reason: String },
    /// Anfitrião -> Participante: sala fechada ou participante removido.
    Closed { reason: String },
    Ping { t_us: u64 },
    Pong { t_us: u64 },
    /// Anfitrião -> Participante: a sala tem senha (`wrong` = a enviada estava errada). Novo na
    /// v1.0.1, no fim do enum: salas sem senha nunca mandam isto, então versões antigas seguem
    /// entrando nelas (por isso não subiu o `PROTOCOL_VERSION`).
    PasswordRequired { wrong: bool },
    /// Participante -> Anfitrião: resposta ao `PasswordRequired`.
    Password(String),
}

/// Erros de senha devolvidos por `RoomClient::connect` (a interface reconhece estes textos).
pub const ERR_PASSWORD_REQUIRED: &str = "SENHA_NECESSARIA";
pub const ERR_PASSWORD_WRONG: &str = "SENHA_INCORRETA";

impl RoomMsg {
    pub fn encode(&self) -> Result<Vec<u8>> {
        encode_framed(self)
    }

    pub fn decode(body: &[u8]) -> Result<Self> {
        Ok(postcard::from_bytes(body)?)
    }
}

// -----------------------------------------------------------------------------
// Extras da sala: chat, desenhos e pings (segundo stream da conexão `ALPN_ROOM`)
//
// Vão num stream bidirecional à parte, aberto por quem entra depois do `Join`. Uma versão antiga nunca
// abre nem aceita esse stream, então nada muda para ela (por isso o `PROTOCOL_VERSION` não subiu): o
// participante novo percebe que o anfitrião não respondeu ao `Hello` e só esconde o chat e os desenhos.
// Mensagem que um lado não conhece é pulada (cada uma tem o tamanho na frente), sem derrubar o stream.

/// Versão dos extras anunciada no `RoomExtra::Hello`.
pub const ROOM_EXTRA_VERSION: u16 = 1;
/// Coordenadas de desenho/ping: 0 a `MARK_SCALE` em cada eixo, relativas ao quadro de vídeo.
pub const MARK_SCALE: u16 = u16::MAX;
/// Pontos por pedaço de traço.
pub const MAX_MARK_POINTS: usize = 64;
/// Mensagens de chat da sala que o anfitrião guarda (só na memória) para quem entra depois.
pub const ROOM_CHAT_HISTORY: usize = 50;

/// Anotação temporária sobre uma transmissão.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Mark {
    /// Pedaço de um traço. `stroke` identifica o traço de quem desenha; `last` encerra.
    Stroke { stroke: u32, points: Vec<[u16; 2]>, last: bool },
    /// Marcação num ponto ("olha aqui").
    Ping { x: u16, y: u16 },
    /// Apaga os traços desta pessoa nesta transmissão.
    Clear,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RoomExtra {
    /// Primeira mensagem nos dois sentidos.
    Hello { version: u16 },
    /// Mensagem de texto da sala. Quem envia manda `from`/`name`/`color` vazios: o anfitrião preenche.
    Chat { from: [u8; 32], name: String, color: String, id: u64, text: String },
    /// Desenho ou ping na transmissão de `stream`. `from` é preenchido pelo anfitrião.
    Mark { from: [u8; 32], stream: [u8; 32], mark: Mark },
    /// Quem transmite liga/desliga desenhos e pings na própria tela (`stream` preenchido pelo anfitrião).
    MarksAllowed { stream: [u8; 32], allowed: bool },
    /// Anfitrião -> todos: quem na sala entende os extras (os outros não veem chat nem desenhos).
    Capable { ids: Vec<[u8; 32]> },
}

impl RoomExtra {
    pub fn encode(&self) -> Result<Vec<u8>> {
        encode_framed(self)
    }

    pub fn decode(body: &[u8]) -> Result<Self> {
        Ok(postcard::from_bytes(body)?)
    }
}

// -----------------------------------------------------------------------------
// Presença entre contatos (`ALPN_CTRL`)

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerProfile {
    pub nick: String,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PeerStatus {
    Online,
    /// Em transmissão avulsa ou dentro de uma sala compartilhada (`room_id` é o código para entrar).
    Live {
        room_id: [u8; 32],
        title: String,
        viewers: u32,
        streams: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Peer {
    Hello { version: u16, profile: PeerProfile, status: PeerStatus },
    Profile(PeerProfile),
    Status(PeerStatus),
    // Daqui para baixo só vai para quem anunciou `PRESENCE_VERSION` no Hello: versões antigas fecham a
    // conexão ao receber uma variante que não conhecem.
    Availability(Availability),
    /// Mensagem de texto entre contatos. `id` serve para confirmar a entrega e descartar repetidas.
    Chat { id: u64, text: String },
    ChatAck { id: u64 },
    /// Logo após o Hello de quem discou: identifica o pedido de amizade. O app redisca sozinho com o mesmo
    /// `id`; um `id` novo é a pessoa pedindo de novo (ex.: depois de uma recusa).
    FriendRequest { id: u64 },
}

/// Versão anunciada no Hello de presença a partir da qual existem status e mensagens. É separada da
/// `PROTOCOL_VERSION` para não recusar salas com quem ainda não atualizou (o campo sempre foi ignorado).
pub const PRESENCE_VERSION: u16 = 6;

/// Status escolhido pela pessoa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Availability {
    #[default]
    Online,
    Away,
    Busy,
    /// Conectada, mas quer aparecer como offline.
    Offline,
}

/// Tamanho máximo de uma mensagem, em caracteres.
pub const MAX_CHAT_CHARS: usize = 1000;

/// Texto vindo de outra pessoa, pronto para mostrar: sem caracteres de controle (nem os invisíveis que
/// invertem a direção do texto, usados para disfarçar links) e com no máximo `max` caracteres.
pub fn clean_text(text: &str, max: usize) -> String {
    let hidden = |c: char| matches!(c, '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}');
    let s: String = text.chars().filter(|&c| c == '\n' || !(c.is_control() || hidden(c))).take(max).collect();
    s.trim().to_string()
}

impl Peer {
    pub fn encode(&self) -> Result<Vec<u8>> {
        encode_framed(self)
    }

    pub fn decode(body: &[u8]) -> Result<Self> {
        Ok(postcard::from_bytes(body)?)
    }
}

// -----------------------------------------------------------------------------
// Cabeçalhos binários de mídia

pub const KIND_VIDEO: u8 = 1;
pub const KIND_AUDIO: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoHeader {
    pub seq: u64,
    /// Instante da captura no relógio do streamer, em microssegundos.
    pub pts_us: i64,
    pub keyframe: bool,
    pub layer: u8,
}

impl VideoHeader {
    pub const LEN: usize = 1 + 8 + 8 + 1 + 1;

    pub fn write(&self, out: &mut Vec<u8>) {
        out.push(KIND_VIDEO);
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.pts_us.to_le_bytes());
        out.push(self.keyframe as u8);
        out.push(self.layer);
    }

    pub fn read(b: &[u8]) -> Result<(Self, &[u8])> {
        if b.len() < Self::LEN || b[0] != KIND_VIDEO {
            bail!("cabeçalho de vídeo inválido");
        }
        let seq = u64::from_le_bytes(b[1..9].try_into()?);
        let pts_us = i64::from_le_bytes(b[9..17].try_into()?);
        Ok((Self { seq, pts_us, keyframe: b[17] != 0, layer: b[18] }, &b[Self::LEN..]))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioHeader {
    pub seq: u32,
    pub pts_us: i64,
}

impl AudioHeader {
    pub const LEN: usize = 1 + 4 + 8;

    pub fn write(&self, out: &mut Vec<u8>) {
        out.push(KIND_AUDIO);
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.pts_us.to_le_bytes());
    }

    pub fn read(b: &[u8]) -> Result<(Self, &[u8])> {
        if b.len() < Self::LEN || b[0] != KIND_AUDIO {
            bail!("cabeçalho de áudio inválido");
        }
        let seq = u32::from_le_bytes(b[1..5].try_into()?);
        let pts_us = i64::from_le_bytes(b[5..13].try_into()?);
        Ok((Self { seq, pts_us }, &b[Self::LEN..]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_roundtrip() {
        let mut v = Vec::new();
        let h = VideoHeader { seq: 42, pts_us: -7, keyframe: true, layer: 1 };
        h.write(&mut v);
        v.extend_from_slice(b"AU");
        let (h2, rest) = VideoHeader::read(&v).unwrap();
        assert_eq!(h, h2);
        assert_eq!(rest, b"AU");

        let mut a = Vec::new();
        let ah = AudioHeader { seq: 9, pts_us: 123 };
        ah.write(&mut a);
        assert_eq!(AudioHeader::read(&a).unwrap().0, ah);
    }

    #[test]
    fn control_and_room_roundtrip() {
        let m = Control::Hello {
            version: PROTOCOL_VERSION,
            origin: [7u8; 32],
            name: "kyo".into(),
            color: "#FF5500".into(),
            decoders: vec![Codec::H264, Codec::Av1],
            relay_slots: 2,
            layer: LAYER_ECONOMY,
        };
        let bytes = m.encode().unwrap();
        let len = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        assert_eq!(Control::decode(&bytes[4..4 + len]).unwrap(), m);

        let rm = RoomMsg::SetStream(None);
        let rbytes = rm.encode().unwrap();
        let rlen = u32::from_le_bytes(rbytes[..4].try_into().unwrap()) as usize;
        assert_eq!(RoomMsg::decode(&rbytes[4..4 + rlen]).unwrap(), rm);
    }

    #[test]
    fn room_extra_roundtrip_and_fixed_order() {
        let all = [
            RoomExtra::Hello { version: ROOM_EXTRA_VERSION },
            RoomExtra::Chat { from: [1; 32], name: "kyo".into(), color: "#FF5500".into(), id: 9, text: "oi".into() },
            RoomExtra::Mark {
                from: [2; 32],
                stream: [3; 32],
                mark: Mark::Stroke { stroke: 7, points: vec![[0, 0], [MARK_SCALE, MARK_SCALE]], last: true },
            },
            RoomExtra::Mark { from: [2; 32], stream: [3; 32], mark: Mark::Ping { x: 10, y: 20 } },
            RoomExtra::MarksAllowed { stream: [3; 32], allowed: false },
            RoomExtra::Capable { ids: vec![[4; 32]] },
        ];
        for m in all {
            let bytes = m.encode().unwrap();
            let len = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
            assert_eq!(RoomExtra::decode(&bytes[4..4 + len]).unwrap(), m);
        }
        // O índice de cada variante vai no fio: versões diferentes precisam concordar (variante nova só no fim).
        assert_eq!(RoomExtra::Hello { version: 1 }.encode().unwrap()[4], 0);
        assert_eq!(RoomExtra::Capable { ids: vec![] }.encode().unwrap()[4], 4);
    }
}
