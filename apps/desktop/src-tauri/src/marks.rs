//! Desenhos e pings na tela de quem transmite.
//!
//! Janela transparente do tamanho exato do que está sendo transmitido (monitor ou janela), que não recebe
//! cliques, não pega o foco e fica fora da captura: quem assiste vê os desenhos pelo próprio app, por cima
//! do vídeo, e não gravados na imagem.
//!
//! Para não pesar nem ficar por cima de um jogo à toa: a janela só é criada no primeiro desenho, só
//! aparece enquanto há desenho (alguns segundos) e é destruída depois de um tempo sem nenhum.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use arca_capture::video::CaptureTarget;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, GetWindowRect, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE,
    HWND_TOPMOST, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use crate::state::AppState;

pub const LABEL: &str = "marks";
/// Fica visível por este tempo depois do último desenho (os traços somem em ~4 s na própria página).
const SHOW_FOR: Duration = Duration::from_secs(6);
/// Sem desenho por este tempo, a janela é destruída (libera a memória do WebView).
const IDLE_DESTROY: Duration = Duration::from_secs(90);

static LAST_MARK: Mutex<Option<Instant>> = Mutex::new(None);
/// Já há uma criação da janela em andamento (vários traços chegam antes de ela existir).
static CREATING: AtomicBool = AtomicBool::new(false);

fn hwnd(w: &WebviewWindow) -> Option<HWND> {
    w.hwnd().ok().map(|h| HWND(h.0 as _))
}

fn create(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    if let Some(w) = app.get_webview_window(LABEL) {
        return Ok(w);
    }
    let w = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html#marks".into()))
        .title("ArcaCast — desenhos")
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .inner_size(400.0, 300.0)
        .build()?;
    if let Some(h) = hwnd(&w) {
        unsafe {
            let _ = SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
            // Nunca rouba o foco (de um jogo, por exemplo) ao aparecer.
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize);
        }
    }
    let _ = w.set_ignore_cursor_events(true);
    Ok(w)
}

/// Chegou um desenho ou ping na nossa transmissão.
pub fn incoming(app: &AppHandle, payload: &Value) {
    let Some(state) = app.try_state::<AppState>() else { return };
    crate::room_extra::remember(&state, payload);
    // Câmera não tem onde desenhar na tela (os desenhos aparecem só na prévia).
    if matches!(state.host_target.lock().unwrap().as_ref(), None | Some(CaptureTarget::Camera { .. })) {
        return;
    }
    *LAST_MARK.lock().unwrap() = Some(Instant::now());
    // Nunca cria a janela aqui: quem chama pode estar na thread principal (comando síncrono), e no
    // Windows criar janela de dentro dela trava o app inteiro. Cria numa tarefa à parte.
    if app.get_webview_window(LABEL).is_none() && !CREATING.swap(true, Ordering::AcqRel) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = create(&app) {
                tracing::warn!("janela de desenhos: {e}");
            }
            CREATING.store(false, Ordering::Release);
        });
    }
}

/// Apaga o que está na tela (quem transmite desligou os desenhos).
pub fn clear(app: &AppHandle) {
    let _ = app.emit_to(LABEL, "marks-clear", ());
    *LAST_MARK.lock().unwrap() = None;
}

pub fn destroy(app: &AppHandle) {
    *LAST_MARK.lock().unwrap() = None;
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.destroy();
    }
}

/// Mantém a janela sobre o que é transmitido e só visível enquanto há desenho.
pub fn spawn_tracker(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut shown = false;
        loop {
            tokio::time::sleep(Duration::from_millis(if shown { 60 } else { 250 })).await;
            let Some(w) = app.get_webview_window(LABEL) else {
                shown = false;
                continue;
            };
            let state = app.state::<AppState>();
            let last = *LAST_MARK.lock().unwrap();
            let hosting = state.hosting.load(Ordering::Acquire);
            if !hosting || last.is_none_or(|t| t.elapsed() > IDLE_DESTROY) {
                destroy(&app);
                shown = false;
                continue;
            }
            let target = state.host_target.lock().unwrap().clone();
            let want = last.is_some_and(|t| t.elapsed() < SHOW_FOR);
            let rect = target
                .as_ref()
                .filter(|t| want && crate::overlay::target_in_front(t, &w))
                .and_then(crate::overlay::capture_rect)
                .filter(|r| r.right > r.left && r.bottom > r.top);
            let Some(h) = hwnd(&w) else { continue };
            match rect {
                Some(r) => unsafe {
                    let mut cur = RECT::default();
                    let _ = GetWindowRect(h, &mut cur);
                    if cur != r || !shown {
                        let _ = SetWindowPos(h, Some(HWND_TOPMOST), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE);
                    }
                    if !shown {
                        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                        shown = true;
                    }
                },
                None => {
                    if shown {
                        unsafe {
                            let _ = ShowWindow(h, SW_HIDE);
                        }
                        shown = false;
                    }
                }
            }
        }
    });
}
