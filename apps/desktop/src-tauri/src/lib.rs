//! App desktop do ArcaCast: ponte entre o motor (Rust) e a UI (React).

mod code;
mod commands;
mod logging;
mod marks;
mod overlay;
mod room_extra;
mod single_instance;
mod social;
mod state;
mod store;
mod tray;
mod updater;

use store::CloseAction;
use tauri::{Emitter, Manager, WindowEvent};

pub fn run() {
    // Impede múltiplas instâncias acumuladas nos ícones ocultos do Windows:
    // se já estiver aberto, restaura a janela existente e encerra imediatamente.
    let Some(instance_guard) = single_instance::SingleInstanceGuard::acquire_or_wake_existing() else {
        return;
    };

    logging::init();

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let handle = app.handle().clone();
            let state = tauri::async_runtime::block_on(state::AppState::init(handle.clone()))?;
            app.manage(state);
            tray::create(&handle)?;
            state::spawn_background(handle.clone());
            overlay::spawn_tracker(handle.clone());
            marks::spawn_tracker(handle.clone());
            instance_guard.spawn_wakeup_listener(handle);
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let app = window.app_handle();
                let st = app.state::<state::AppState>();
                let action = st.store.lock().unwrap().close_action;
                match action {
                    CloseAction::Quit => app.exit(0),
                    CloseAction::Tray => {
                        if let Some(h) = st.host.lock().unwrap().as_ref() {
                            h.set_preview(None);
                        }
                        let _ = app.emit("window-visibility", false);
                        let _ = window.hide();
                    }
                    CloseAction::Ask => {
                        let _ = window.show();
                        let _ = window.unminimize();
                        let _ = window.set_focus();
                        let _ = app.emit("close-requested", ());
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::set_profile,
            commands::set_decoders,
            commands::list_targets,
            commands::target_thumbnail,
            commands::list_audio_apps,
            commands::create_room,
            commands::join_room,
            commands::leave_room,
            commands::room_status,
            commands::set_room_policy,
            commands::set_room_password,
            commands::start_host,
            commands::update_host,
            commands::stop_host,
            commands::subscribe_host_preview,
            commands::stop_host_preview,
            commands::request_preview_keyframe,
            commands::host_status,
            commands::set_host_bitrate,
            commands::set_source_gain,
            commands::respond_join,
            commands::kick,
            commands::watch,
            commands::set_watch_quality,
            commands::stop_watch,
            commands::viewer_status,
            commands::set_volume,
            commands::request_keyframe,
            commands::list_contacts,
            commands::add_contact,
            commands::remove_contact,
            commands::list_friend_requests,
            commands::check_update,
            commands::log_ui,
            commands::diagnostics,
            commands::open_logs,
            commands::open_camera_privacy,
            commands::install_update,
            commands::get_auto_update,
            commands::set_auto_update,
            social::get_prefs,
            social::set_availability,
            social::set_auto_away,
            social::set_overlay,
            social::list_chats,
            social::send_chat,
            social::read_chat,
            social::clear_chat,
            commands::respond_friend_request,
            room_extra::room_extras,
            room_extra::send_room_chat,
            room_extra::send_mark,
            room_extra::set_marks_allowed,
            room_extra::recent_marks,
            commands::show_main,
            commands::get_close_action,
            commands::set_close_action,
            commands::hide_to_tray,
            commands::quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o ArcaCast");
}
