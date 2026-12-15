//! Status (Online/Ausente/Ocupado/Offline), mensagens entre contatos e preferências da interface.
//!
//! As mensagens ficam só na memória, nos dois PCs: nada é gravado em disco nem vai para o log, e tudo some
//! ao fechar o ArcaCast.

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arca_proto::Availability;
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

use crate::state::AppState;

type CmdResult<T> = Result<T, String>;

/// Mensagens guardadas por conversa.
const KEEP: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum OverlayPos {
    TopLeft,
    #[default]
    Top,
    TopRight,
    BottomLeft,
    Bottom,
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OverlayStyle {
    /// Abre com o texto completo e encolhe sozinho.
    #[default]
    Auto,
    /// Sempre com o texto completo.
    Full,
    /// Só o ponto e o número de pessoas.
    Compact,
    /// Só o ponto.
    Dot,
}

/// Aviso "AO VIVO" sobre o que está sendo transmitido.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OverlayCfg {
    pub enabled: bool,
    pub position: OverlayPos,
    pub style: OverlayStyle,
    /// 30 a 100.
    pub opacity: u8,
    /// Mostra quem entrou e saiu.
    pub notify_people: bool,
}

impl Default for OverlayCfg {
    fn default() -> Self {
        Self { enabled: true, position: OverlayPos::Top, style: OverlayStyle::Auto, opacity: 100, notify_people: true }
    }
}

/// Há quanto tempo ninguém mexe no teclado nem no mouse.
fn idle_time() -> Duration {
    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if !GetLastInputInfo(&mut li).as_bool() {
            return Duration::ZERO;
        }
        Duration::from_millis(GetTickCount().wrapping_sub(li.dwTime) as u64)
    }
}

/// Status que os amigos veem: o escolhido, ou "Ausente" sozinho depois de um tempo sem mexer no PC.
pub fn effective(state: &AppState) -> Availability {
    let (chosen, away_min) = {
        let s = state.store.lock().unwrap();
        (s.availability, s.auto_away_min)
    };
    let in_room = state.room_snap.lock().unwrap().is_some();
    let idle = away_min > 0 && !in_room && idle_time() >= Duration::from_secs(away_min as u64 * 60);
    if chosen == Availability::Online && idle {
        Availability::Away
    } else {
        chosen
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    availability: Availability,
    auto_away_min: u8,
    overlay: OverlayCfg,
}

#[tauri::command]
pub fn get_prefs(state: State<'_, AppState>) -> Prefs {
    let s = state.store.lock().unwrap();
    Prefs { availability: s.availability, auto_away_min: s.auto_away_min, overlay: s.overlay.clone() }
}

fn save(state: &AppState, f: impl FnOnce(&mut crate::store::Store)) -> CmdResult<()> {
    let mut s = state.store.lock().unwrap();
    f(&mut s);
    s.save().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_availability(state: State<'_, AppState>, availability: Availability) -> CmdResult<()> {
    save(&state, |s| s.availability = availability)?;
    state.presence.set_availability(effective(&state));
    Ok(())
}

#[tauri::command]
pub fn set_auto_away(state: State<'_, AppState>, minutes: u8) -> CmdResult<()> {
    save(&state, |s| s.auto_away_min = minutes.min(120))
}

#[tauri::command]
pub fn set_overlay(state: State<'_, AppState>, overlay: OverlayCfg) -> CmdResult<()> {
    save(&state, |s| s.overlay = OverlayCfg { opacity: overlay.opacity.clamp(30, 100), ..overlay })
}

// ------------------------------------------------------------------ mensagens

#[derive(Serialize, Clone)]
pub struct ChatMsg {
    mine: bool,
    text: String,
    /// Milissegundos desde 1970, no relógio deste PC.
    at: u64,
}

#[derive(Serialize, Clone, Default)]
pub struct Chat {
    messages: Vec<ChatMsg>,
    unread: u32,
}

impl Chat {
    fn push(&mut self, mine: bool, text: String) {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        self.messages.push(ChatMsg { mine, text, at });
        if self.messages.len() > KEEP {
            self.messages.remove(0);
        }
    }
}

/// Chega uma mensagem de um contato (a presença já conferiu quem é, o tamanho e o ritmo).
pub fn on_message(app: &AppHandle, id: EndpointId, text: String) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let key = id.to_string();
    {
        let mut chats = state.chats.lock().unwrap();
        let chat = chats.entry(key.clone()).or_default();
        chat.push(false, text);
        chat.unread += 1;
    }
    let _ = app.emit("chat", serde_json::json!({ "id": key, "incoming": true }));
    // Ocupado: a mensagem chega, mas sem piscar nada na barra de tarefas.
    let quiet = state.store.lock().unwrap().availability == Availability::Busy;
    if let (false, Some(w)) = (quiet, app.get_webview_window("main")) {
        if !w.is_focused().unwrap_or(true) {
            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
    }
}

#[tauri::command]
pub fn list_chats(state: State<'_, AppState>) -> HashMap<String, Chat> {
    state.chats.lock().unwrap().clone()
}

#[tauri::command]
pub async fn send_chat(app: AppHandle, state: State<'_, AppState>, id: String, text: String) -> CmdResult<()> {
    if state.store.lock().unwrap().availability == Availability::Offline {
        return Err("Você está aparecendo como Offline. Mude seu status para mandar mensagens.".into());
    }
    let to: EndpointId = id.parse().map_err(|_| "contato inválido".to_string())?;
    let presence = state.presence.clone();
    presence.send_chat(to, &text).await.map_err(|e| e.to_string())?;
    let text = arca_proto::clean_text(&text, arca_proto::MAX_CHAT_CHARS);
    state.chats.lock().unwrap().entry(id.clone()).or_default().push(true, text);
    let _ = app.emit("chat", serde_json::json!({ "id": id, "incoming": false }));
    Ok(())
}

#[tauri::command]
pub fn read_chat(state: State<'_, AppState>, id: String) {
    if let Some(c) = state.chats.lock().unwrap().get_mut(&id) {
        c.unread = 0;
    }
}

#[tauri::command]
pub fn clear_chat(state: State<'_, AppState>, id: String) {
    state.chats.lock().unwrap().remove(&id);
}
