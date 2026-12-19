//! Chat da sala, desenhos e pings sobre as transmissões.
//!
//! Tudo é temporário: fica só na memória enquanto a sala existe (nada em disco nem no log). Os desenhos
//! somem sozinhos em poucos segundos na tela de cada um. Passa pelo anfitrião da sala (`RoomHost`), que
//! confere o autor, o tamanho e o ritmo antes de repassar.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use arca_proto::{Mark, RoomExtra, MARK_SCALE, MAX_CHAT_CHARS, MAX_MARK_POINTS, ROOM_CHAT_HISTORY};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::AppState;

type CmdResult<T> = Result<T, String>;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RoomChatMsg {
    from: String,
    name: String,
    color: String,
    text: String,
    /// Milissegundos desde 1970, no relógio deste PC.
    at: u64,
    mine: bool,
}

/// Desenho ou ping como a interface manda e recebe.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MarkDto {
    Stroke { stroke: u32, points: Vec<[u16; 2]>, last: bool },
    Ping { x: u16, y: u16 },
    Clear,
}

impl From<Mark> for MarkDto {
    fn from(m: Mark) -> Self {
        match m {
            Mark::Stroke { stroke, points, last } => MarkDto::Stroke { stroke, points, last },
            Mark::Ping { x, y } => MarkDto::Ping { x, y },
            Mark::Clear => MarkDto::Clear,
        }
    }
}

impl From<MarkDto> for Mark {
    fn from(m: MarkDto) -> Self {
        match m {
            MarkDto::Stroke { stroke, mut points, last } => {
                points.truncate(MAX_MARK_POINTS);
                Mark::Stroke { stroke, points, last }
            }
            MarkDto::Ping { x, y } => Mark::Ping { x: x.min(MARK_SCALE), y: y.min(MARK_SCALE) },
            MarkDto::Clear => Mark::Clear,
        }
    }
}

/// Estado dos extras da sala atual.
#[derive(Default)]
pub struct RoomExtras {
    /// O anfitrião da sala entende chat e desenhos (sempre, quando somos nós).
    available: bool,
    chat: VecDeque<RoomChatMsg>,
    /// Quem na sala entende os extras (EndpointId em hex).
    capable: HashSet<String>,
    /// Transmissões com desenhos e pings desligados por quem transmite.
    marks_off: HashSet<String>,
    next_id: u64,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn hex(id: &[u8; 32]) -> String {
    EndpointId::from_bytes(id).map(|e| e.to_string()).unwrap_or_default()
}

/// Nome e cor de um membro da sala (para o ping mostrar quem foi).
fn who(state: &AppState, id: &[u8; 32]) -> (String, String) {
    if *id == *state.ep.id().as_bytes() {
        let p = state.store.lock().unwrap().profile.clone();
        return (p.nick, p.color);
    }
    state
        .room_snap
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|s| s.members.iter().find(|m| m.id == *id))
        .map(|m| (m.name.clone(), m.color.clone()))
        .unwrap_or_default()
}

/// Começa do zero (ao entrar, criar ou sair de uma sala).
pub fn reset(state: &AppState, available: bool) {
    let mut x = state.extras.lock().unwrap();
    let next_id = x.next_id;
    *x = RoomExtras { available, next_id, ..Default::default() };
    if available {
        x.capable.insert(state.ep.id().to_string());
    }
}

fn push_chat(x: &mut RoomExtras, m: RoomChatMsg) {
    x.chat.push_back(m);
    while x.chat.len() > ROOM_CHAT_HISTORY * 2 {
        x.chat.pop_front();
    }
}

/// O anfitrião da sala em que entramos respondeu: chat e desenhos disponíveis.
pub fn on_ready(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else { return };
    {
        let mut x = state.extras.lock().unwrap();
        x.available = true;
        x.capable.insert(state.ep.id().to_string());
    }
    // Já estávamos transmitindo quando a sala respondeu: avisa se os desenhos estão desligados.
    if state.hosting.load(Ordering::Acquire) {
        announce_marks_allowed(&state);
    }
    let _ = app.emit("room-extra", ());
}

/// Mensagem extra vinda da sala (do anfitrião, ou dos participantes quando somos o anfitrião).
pub fn on_extra(app: &AppHandle, msg: RoomExtra) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let me = state.ep.id().to_string();
    match msg {
        RoomExtra::Chat { from, name, color, text, .. } => {
            let from = hex(&from);
            let m = RoomChatMsg {
                mine: from == me,
                from,
                name: arca_proto::clean_text(&name, 24).replace('\n', " "),
                color: arca_proto::clean_text(&color, 40),
                text: arca_proto::clean_text(&text, MAX_CHAT_CHARS),
                at: now_ms(),
            };
            if m.text.is_empty() {
                return;
            }
            push_chat(&mut state.extras.lock().unwrap(), m.clone());
            let _ = app.emit("room-chat", m);
        }
        RoomExtra::Mark { from, stream, mark } => {
            let (name, color) = who(&state, &from);
            let payload = json!({ "from": hex(&from), "name": name, "color": color, "stream": hex(&stream), "mark": MarkDto::from(mark) });
            if hex(&stream) == me && state.hosting.load(Ordering::Acquire) {
                crate::marks::incoming(app, &payload);
            }
            let _ = app.emit("room-mark", payload);
        }
        RoomExtra::MarksAllowed { stream, allowed } => {
            let s = hex(&stream);
            {
                let mut x = state.extras.lock().unwrap();
                if allowed {
                    x.marks_off.remove(&s);
                } else {
                    x.marks_off.insert(s);
                }
            }
            let _ = app.emit("room-extra", ());
        }
        RoomExtra::Capable { ids } => {
            {
                let mut x = state.extras.lock().unwrap();
                x.capable = ids.iter().map(hex).collect();
                x.capable.insert(me);
            }
            let _ = app.emit("room-extra", ());
        }
        RoomExtra::Hello { .. } => {}
    }
}

/// Manda pela sala em que estamos (como anfitrião ou participante).
fn send(state: &AppState, msg: RoomExtra) -> CmdResult<()> {
    if state.room_host.is_open() {
        state.room_host.send_extra(msg);
        return Ok(());
    }
    match state.room_client.lock().unwrap().as_ref() {
        Some(c) => c.send_extra(msg).map_err(|e| e.to_string()),
        None => Err("você não está numa sala".into()),
    }
}

/// Conta à sala se a nossa tela aceita desenhos (chamado ao começar a transmitir e ao mudar a escolha).
pub fn announce_marks_allowed(state: &AppState) {
    let allowed = state.store.lock().unwrap().marks_allowed;
    let me = state.ep.id().to_string();
    {
        let mut x = state.extras.lock().unwrap();
        if allowed {
            x.marks_off.remove(&me);
        } else {
            x.marks_off.insert(me);
        }
    }
    let _ = send(state, RoomExtra::MarksAllowed { stream: [0; 32], allowed });
}

#[tauri::command]
pub fn room_extras(state: State<'_, AppState>) -> Value {
    let x = state.extras.lock().unwrap();
    json!({
        "available": x.available,
        "capable": x.capable.iter().collect::<Vec<_>>(),
        "marksOff": x.marks_off.iter().collect::<Vec<_>>(),
        "myMarksAllowed": state.store.lock().unwrap().marks_allowed,
        "chat": x.chat.iter().collect::<Vec<_>>(),
    })
}

// Os comandos abaixo são `async` para não rodarem na thread principal (ver `marks::incoming`).
#[tauri::command]
pub async fn send_room_chat(app: AppHandle, state: State<'_, AppState>, text: String) -> CmdResult<()> {
    let text = arca_proto::clean_text(&text, MAX_CHAT_CHARS);
    if text.is_empty() {
        return Ok(());
    }
    let id = {
        let mut x = state.extras.lock().unwrap();
        x.next_id += 1;
        x.next_id
    };
    send(&state, RoomExtra::Chat { from: [0; 32], name: String::new(), color: String::new(), id, text: text.clone() })?;
    let profile = state.store.lock().unwrap().profile.clone();
    let m = RoomChatMsg { from: state.ep.id().to_string(), name: profile.nick, color: profile.color, text, at: now_ms(), mine: true };
    push_chat(&mut state.extras.lock().unwrap(), m.clone());
    let _ = app.emit("room-chat", m);
    Ok(())
}

#[tauri::command]
pub async fn send_mark(app: AppHandle, state: State<'_, AppState>, stream: String, mark: MarkDto) -> CmdResult<()> {
    let sid: EndpointId = stream.parse().map_err(|_| "transmissão inválida".to_string())?;
    if state.extras.lock().unwrap().marks_off.contains(&stream) {
        return Err("quem transmite desligou os desenhos".into());
    }
    send(&state, RoomExtra::Mark { from: [0; 32], stream: *sid.as_bytes(), mark: mark.clone().into() })?;
    // Desenho na nossa própria tela também aparece no aviso sobre o que transmitimos.
    if sid == state.ep.id() && state.hosting.load(Ordering::Acquire) {
        let (name, color) = who(&state, sid.as_bytes());
        let payload = json!({ "from": stream, "name": name, "color": color, "stream": stream, "mark": mark });
        crate::marks::incoming(&app, &payload);
        let _ = app.emit("room-mark", payload);
    }
    Ok(())
}

#[tauri::command]
pub async fn set_marks_allowed(app: AppHandle, state: State<'_, AppState>, allowed: bool) -> CmdResult<()> {
    {
        let mut s = state.store.lock().unwrap();
        s.marks_allowed = allowed;
        s.save().map_err(|e| e.to_string())?;
    }
    if state.hosting.load(Ordering::Acquire) {
        announce_marks_allowed(&state);
    }
    if !allowed {
        crate::marks::clear(&app);
    }
    let _ = app.emit("room-extra", ());
    Ok(())
}

/// Desenhos dos últimos segundos na nossa tela (a janela que os mostra pode ter aberto depois).
#[tauri::command]
pub fn recent_marks(state: State<'_, AppState>) -> Vec<Value> {
    let mut r = state.recent_marks.lock().unwrap();
    r.retain(|(t, _)| t.elapsed().as_secs() < 4);
    r.iter().map(|(_, v)| v.clone()).collect()
}

/// Guarda para `recent_marks`.
pub fn remember(state: &AppState, payload: &Value) {
    let mut r = state.recent_marks.lock().unwrap();
    r.retain(|(t, _)| t.elapsed().as_secs() < 4);
    if r.len() < 400 {
        r.push_back((Instant::now(), payload.clone()));
    }
}
