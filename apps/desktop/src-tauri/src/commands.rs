//! Comandos chamados pela UI (Tauri IPC).

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use arca_capture::appinfo;
use arca_capture::audio::{list_audio_apps as enum_audio, LoopbackMode};
use arca_capture::video::{list_cameras, list_monitors, list_windows, snapshot_with, CaptureTarget, Downscaler, D3D};
use arca_codec::VideoCodec;
use arca_engine::{
    AudioSelection, HostConfig, HostPreviewSink, HostSession, VideoSettings, VideoSink, ViewerSession, WatchOptions,
};
use arca_net::media::{JoinPolicy, MediaHost};
use arca_net::room::{RoomClient, RoomClientEvent};
use arca_proto::{Codec, Control, Member, PeerProfile, RoomSnapshot, VideoHeader, VideoInfo, MAX_ROOM_STREAMS};
use base64::Engine;
use bytes::Bytes;
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::{AppState, ViewerEntry};
use crate::store::{CloseAction, Contact, Profile};

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

#[derive(Serialize)]
pub struct AppInfo {
    id: String,
    code: String,
    profile: Profile,
    version: String,
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    let id = state.ep.id();
    AppInfo {
        id: id.to_string(),
        code: crate::code::encode(&id),
        profile: state.store.lock().unwrap().profile.clone(),
        version: env!("CARGO_PKG_VERSION").into(),
    }
}

#[tauri::command]
pub fn set_profile(state: State<'_, AppState>, nick: String, color: String) -> CmdResult<()> {
    let nick: String = nick.trim().chars().take(24).collect();
    let color: String = color.trim().chars().take(32).collect();
    if nick.is_empty() {
        return Err("apelido vazio".into());
    }
    let decoders = state.decoders.lock().unwrap().clone();
    let mut store = state.store.lock().unwrap();
    store.profile = Profile { nick: nick.clone(), color: color.clone() };
    store.save().map_err(err)?;
    drop(store);
    state.presence.set_profile(PeerProfile { nick: nick.clone(), color: color.clone() });
    state.room_host.set_owner_profile(nick, color, decoders);
    Ok(())
}

/// Registra os codecs que o WebCodecs desta máquina decodifica em hardware/software.
#[tauri::command]
pub fn set_decoders(state: State<'_, AppState>, codecs: Vec<String>) {
    let mut out = vec![Codec::H264];
    for c in codecs {
        match c.to_ascii_lowercase().as_str() {
            "hevc" | "h265" if !out.contains(&Codec::Hevc) => out.push(Codec::Hevc),
            "av1" if !out.contains(&Codec::Av1) => out.push(Codec::Av1),
            _ => {}
        }
    }
    *state.decoders.lock().unwrap() = out.clone();
    let p = state.store.lock().unwrap().profile.clone();
    state.room_host.set_owner_profile(p.nick, p.color, out);
}

// ------------------------------------------------------------------ fontes

fn icon_for(state: &AppState, path: Option<&str>) -> Option<String> {
    let path = path?;
    let mut icons = state.icons.lock().unwrap();
    icons.entry(path.to_string()).or_insert_with(|| appinfo::icon_png(path).map(|p| data_url("image/png", &p))).clone()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetDto {
    id: String,
    kind: &'static str,
    title: String,
    app_name: String,
    icon: Option<String>,
    width: i32,
    height: i32,
    app_root_pid: u32,
    minimized: bool,
}

fn target_id(t: &CaptureTarget) -> String {
    match t {
        CaptureTarget::Monitor { handle, .. } => format!("m:{handle}"),
        CaptureTarget::Window { handle, .. } => format!("w:{handle}"),
        CaptureTarget::Camera { id, .. } => format!("c:{id}"),
    }
}

fn find_target(id: &str) -> CmdResult<CaptureTarget> {
    if let Some(cam) = id.strip_prefix("c:") {
        return list_cameras()
            .map_err(err)?
            .into_iter()
            .find(|c| c.id == cam)
            .map(|c| CaptureTarget::Camera { id: c.id, name: c.name })
            .ok_or_else(|| "a câmera foi desconectada".into());
    }
    let mut targets: Vec<CaptureTarget> = list_monitors().map_err(err)?;
    targets.extend(list_windows().map_err(err)?);
    targets.into_iter().find(|t| target_id(t) == id).ok_or_else(|| "a janela/monitor não existe mais".into())
}

#[tauri::command]
pub async fn list_targets(state: State<'_, AppState>) -> CmdResult<Vec<TargetDto>> {
    let mut out = Vec::new();
    for (i, m) in list_monitors().map_err(err)?.into_iter().enumerate() {
        if let CaptureTarget::Monitor { width, height, primary, .. } = &m {
            out.push(TargetDto {
                id: target_id(&m),
                kind: "monitor",
                title: format!("Monitor {}", i + 1),
                app_name: if *primary { "Principal".into() } else { String::new() },
                icon: None,
                width: *width,
                height: *height,
                app_root_pid: 0,
                minimized: false,
            });
        }
    }
    for w in list_windows().map_err(err)? {
        if let CaptureTarget::Window { title, exe, app_root_pid, pid, .. } = &w {
            let meta = appinfo::app_meta(*pid);
            let app_name = meta.display_name.clone().unwrap_or_else(|| exe.trim_end_matches(".exe").to_string());
            out.push(TargetDto {
                id: target_id(&w),
                kind: "window",
                title: title.clone(),
                app_name,
                icon: icon_for(&state, meta.path.as_deref()),
                width: 0,
                height: 0,
                app_root_pid: *app_root_pid,
                minimized: !w.is_visible(),
            });
        }
    }
    // Câmeras: falha ao enumerar não impede de listar telas e janelas.
    for c in tauri::async_runtime::spawn_blocking(list_cameras).await.ok().and_then(|r| r.ok()).unwrap_or_default() {
        let t = CaptureTarget::Camera { id: c.id, name: c.name.clone() };
        out.push(TargetDto {
            id: target_id(&t),
            kind: "camera",
            title: c.name,
            app_name: "Câmera".into(),
            icon: None,
            width: 0,
            height: 0,
            app_root_pid: 0,
            minimized: false,
        });
    }
    Ok(out)
}

/// Miniatura acelerada por GPU (reaproveita `D3D` e `Downscaler` sem copiar texturas 4K para a CPU).
#[tauri::command]
pub async fn target_thumbnail(app: AppHandle, id: String) -> CmdResult<Option<String>> {
    // Abrir a câmera só para a miniatura acenderia a luz dela a cada atualização da lista.
    if id.starts_with("c:") {
        return Ok(None);
    }
    let target = find_target(&id)?;
    if !target.is_visible() {
        return Ok(None);
    }
    let jpeg = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Option<Vec<u8>>> {
        let state = app.state::<AppState>();
        let mut g = state.thumb_gpu.lock().unwrap();
        if g.is_none() {
            *g = Some((D3D::new(None)?, Downscaler::new()));
        }
        let (d3d, scaler) = g.as_mut().unwrap();
        snapshot_with(scaler, d3d, &target, 480, 270)
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    Ok(jpeg.map(|j| data_url("image/jpeg", &j)))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioAppDto {
    pid: u32,
    name: String,
    exe: String,
    icon: Option<String>,
    active: bool,
    peak: f32,
}

#[tauri::command]
pub async fn list_audio_apps(state: State<'_, AppState>) -> CmdResult<Vec<AudioAppDto>> {
    let apps = tauri::async_runtime::spawn_blocking(enum_audio).await.map_err(err)?.map_err(err)?;
    Ok(apps
        .into_iter()
        .map(|a| {
            let meta = appinfo::app_meta(a.root_pid);
            AudioAppDto {
                pid: a.root_pid,
                name: meta.display_name.clone().unwrap_or(a.name),
                exe: a.exe,
                icon: icon_for(&state, meta.path.as_deref()),
                active: a.active,
                peak: a.peak,
            }
        })
        .collect())
}

// ------------------------------------------------------------------ Salas Multi-Streamer (estilo Discord)

fn policy_of(s: &str) -> JoinPolicy {
    match s {
        "open" => JoinPolicy::Open,
        "ask" => JoinPolicy::AskAll,
        _ => JoinPolicy::ContactsOrAsk,
    }
}

fn policy_str(p: JoinPolicy) -> &'static str {
    match p {
        JoinPolicy::Open => "open",
        JoinPolicy::ContactsOrAsk => "contacts",
        JoinPolicy::AskAll => "ask",
    }
}

fn room_snapshot_json(state: &AppState, snap: &RoomSnapshot) -> Value {
    let room_id = EndpointId::from_bytes(&snap.room_id).ok();
    let room_code = room_id.map(|id| crate::code::encode(&id)).unwrap_or_default();
    let is_owner = room_id == Some(state.ep.id());
    let pending = if is_owner {
        state
            .all_pending_requests()
            .into_iter()
            .map(|p| json!({"id": p.id.to_string(), "name": p.name, "color": p.color}))
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    json!({
        "roomId": room_id.map(|i| i.to_string()).unwrap_or_default(),
        "roomCode": room_code,
        "ownerName": snap.owner_name,
        "isOwner": is_owner,
        "hasPassword": if is_owner { state.room_host.has_password() } else { state.room_locked.load(Ordering::Acquire) },
        "policy": policy_str(state.room_host.policy()),
        "maxStreams": MAX_ROOM_STREAMS,
        "commonCodecs": snap.common_codecs.iter().map(|c| match c {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
            Codec::Av1 => "av1",
        }).collect::<Vec<_>>(),
        "members": snap.members.iter().map(|m| {
            let mid = EndpointId::from_bytes(&m.id).ok();
            json!({
                "id": mid.map(|i| i.to_string()).unwrap_or_default(),
                "code": mid.map(|i| crate::code::encode(&i)).unwrap_or_default(),
                "name": m.name,
                "color": m.color,
                "isOwner": m.is_owner,
                "direct": m.direct,
                "rttMs": m.rtt_ms,
            })
        }).collect::<Vec<_>>(),
        "streams": snap.streams.iter().map(|s| {
            let sid = EndpointId::from_bytes(&s.streamer_id).ok();
            json!({
                "streamerId": sid.map(|i| i.to_string()).unwrap_or_default(),
                "streamerCode": sid.map(|i| crate::code::encode(&i)).unwrap_or_default(),
                "streamerName": s.streamer_name,
                "streamerColor": s.streamer_color,
                "title": s.title,
                "codec": format!("{:?}", s.codec),
                "width": s.width,
                "height": s.height,
                "fps": s.fps,
                "hasAudio": s.has_audio,
                "viewers": s.viewers,
            })
        }).collect::<Vec<_>>(),
        "pending": pending,
    })
}

/// Cria uma sala compartilhada onde nós somos o anfitrião.
#[tauri::command]
pub async fn create_room(
    app: AppHandle,
    state: State<'_, AppState>,
    policy: Option<String>,
    password: Option<String>,
) -> CmdResult<Value> {
    leave_room_internal(&app, &state).await;
    let pol = policy_of(policy.as_deref().unwrap_or("contacts"));
    let contacts: Vec<EndpointId> = state.store.lock().unwrap().contacts.iter().filter_map(|c| c.id.parse().ok()).collect();
    state.room_host.set_contacts(contacts);
    state.room_host.set_password(password);
    state.media.set_room_only(state.room_host.has_password());
    state.room_host.open(pol);
    crate::room_extra::reset(&state, true);
    let snap = state.room_host.snapshot();
    *state.room_snap.lock().unwrap() = Some(snap.clone());
    Ok(room_snapshot_json(&state, &snap))
}

/// Entra na sala compartilhada de um amigo pelo código `ARCA-...`.
#[tauri::command]
pub async fn join_room(
    app: AppHandle,
    state: State<'_, AppState>,
    code: String,
    password: Option<String>,
) -> CmdResult<Value> {
    let target = crate::code::decode(&code).map_err(err)?;
    if target == state.ep.id() {
        if !state.room_host.is_open() {
            return create_room(app, state, None, None).await;
        }
        let snap = state.room_host.snapshot();
        return Ok(room_snapshot_json(&state, &snap));
    }

    leave_room_internal(&app, &state).await;
    let profile = state.store.lock().unwrap().profile.clone();
    let decoders = state.decoders.lock().unwrap().clone();
    let app_pending = app.clone();
    let locked = password.as_deref().is_some_and(|p| !p.trim().is_empty());
    let (client, mut rx) = RoomClient::connect(&state.ep, target, profile.nick, profile.color, decoders, password, move || {
        let _ = app_pending.emit("room-pending", ());
    })
    .await
    .map_err(|e| format!("{e:#}"))?;

    let snap = client.snapshot().ok_or("sem estado inicial da sala")?;
    // Só mandamos senha quando a sala pede; se entramos com ela, a sala é trancada.
    state.room_locked.store(locked, Ordering::Release);
    crate::room_extra::reset(&state, client.extra_ready());
    let ids: Vec<EndpointId> = snap.members.iter().filter_map(|m| EndpointId::from_bytes(&m.id).ok()).collect();
    state.media.set_room_members(ids);
    *state.room_snap.lock().unwrap() = Some(snap.clone());
    *state.room_client.lock().unwrap() = Some(client);

    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(ev) = rx.recv().await {
            let st = app2.state::<AppState>();
            match ev {
                RoomClientEvent::Pending => {
                    let _ = app2.emit("room-pending", ());
                }
                RoomClientEvent::State(s) => {
                    let ids: Vec<EndpointId> = s.members.iter().filter_map(|m| EndpointId::from_bytes(&m.id).ok()).collect();
                    st.media.set_room_members(ids);
                    *st.room_snap.lock().unwrap() = Some(s);
                    let _ = app2.emit("room-updated", ());
                }
                RoomClientEvent::StreamRejected(reason) => {
                    // O coordenador recusou por já haver 2 transmissões: encerra captura local.
                    let _ = stop_host_internal(&app2, &st).await;
                    let _ = app2.emit("room", json!({"type": "stream-rejected", "reason": reason}));
                }
                RoomClientEvent::ExtraReady => crate::room_extra::on_ready(&app2),
                RoomClientEvent::Extra(msg) => crate::room_extra::on_extra(&app2, msg),
                RoomClientEvent::Closed(reason) => {
                    *st.room_client.lock().unwrap() = None;
                    crate::room_extra::reset(&st, false);
                    *st.room_snap.lock().unwrap() = None;
                    st.media.set_room_members(std::iter::empty());
                    let _ = stop_host_internal(&app2, &st).await;
                    stop_all_watches(&st);
                    let _ = app2.emit("room-closed", reason);
                    break;
                }
            }
        }
    });

    Ok(room_snapshot_json(&state, &snap))
}

#[tauri::command]
pub async fn leave_room(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    leave_room_internal(&app, &state).await;
    Ok(())
}

async fn leave_room_internal(app: &AppHandle, state: &AppState) {
    let _ = stop_host_internal(app, state).await;
    stop_all_watches(state);
    if state.room_host.is_open() {
        state.room_host.close("sala encerrada pelo anfitrião");
    }
    if let Some(c) = state.room_client.lock().unwrap().take() {
        c.close();
    }
    *state.room_snap.lock().unwrap() = None;
    crate::room_extra::reset(state, false);
    state.media.set_room_members(std::iter::empty());
    state.room_host.set_password(None);
    state.room_locked.store(false, Ordering::Release);
    state.media.set_room_only(false);
}

#[tauri::command]
pub fn room_status(state: State<'_, AppState>) -> Option<Value> {
    let snap = if state.room_host.is_open() {
        let s = state.room_host.snapshot();
        *state.room_snap.lock().unwrap() = Some(s.clone());
        Some(s)
    } else {
        state.room_snap.lock().unwrap().clone()
    }?;
    Some(room_snapshot_json(&state, &snap))
}

/// Define, troca ou remove (vazia) a senha da sala que hospedamos. Quem já está dentro continua.
#[tauri::command]
pub fn set_room_password(state: State<'_, AppState>, password: Option<String>) -> CmdResult<()> {
    if !state.room_host.is_open() {
        return Err("só quem criou a sala pode mudar a senha".into());
    }
    state.room_host.set_password(password);
    state.media.set_room_only(state.room_host.has_password());
    Ok(())
}

#[tauri::command]
pub fn set_room_policy(state: State<'_, AppState>, policy: String) {
    let p = policy_of(&policy);
    state.room_host.set_policy(p);
    state.media.set_policy(p);
}

// ------------------------------------------------------------------ transmitir

#[derive(Deserialize, Clone)]
pub struct AudioReq {
    pid: u32,
    name: String,
    gain: f32,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct HostReq {
    target_id: String,
    audio: Vec<AudioReq>,
    exclude_pid: Option<u32>,
    codec: String,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
    show_cursor: bool,
    max_direct: usize,
    policy: String,
    /// Senha da sala aberta junto com a transmissão (vazia = sem senha).
    #[serde(default)]
    password: Option<String>,
}

fn audio_of(req: &HostReq) -> Vec<AudioSelection> {
    let mut audio: Vec<AudioSelection> = req
        .audio
        .iter()
        .map(|a| AudioSelection { pid: a.pid, name: a.name.clone(), mode: LoopbackMode::Include, gain: a.gain })
        .collect();
    if let Some(pid) = req.exclude_pid {
        audio.push(AudioSelection { pid, name: "Áudio do PC".into(), mode: LoopbackMode::Exclude, gain: 1.0 });
    }
    audio
}

fn pick_safe_codec(requested: &str, snap: Option<&RoomSnapshot>) -> VideoCodec {
    let want = match requested {
        "av1" => VideoCodec::Av1,
        "hevc" => VideoCodec::Hevc,
        _ => VideoCodec::H264,
    };
    if let Some(s) = snap {
        let proto_c = arca_engine::to_proto(want);
        if !s.common_codecs.contains(&proto_c) {
            return VideoCodec::H264;
        }
    }
    want
}

fn learned_modes(state: &AppState) -> Vec<(String, arca_engine::EncoderMode)> {
    state
        .store
        .lock()
        .unwrap()
        .encoder_modes
        .iter()
        .filter_map(|(k, v)| arca_engine::EncoderMode::parse(v).map(|m| (k.clone(), m)))
        .collect()
}

/// Guarda o modo de encoder que a sessão precisou usar nesta placa (só quando não é o normal).
fn remember_encoder_mode(state: &AppState, s: &arca_engine::HostStats) {
    if s.adapter_key.is_empty() || s.encoder_mode == arca_engine::EncoderMode::Auto {
        return;
    }
    let mut store = state.store.lock().unwrap();
    let mode = s.encoder_mode.as_str().to_string();
    if store.encoder_modes.get(&s.adapter_key) != Some(&mode) {
        tracing::info!("lembrando encoder no modo {mode} para {}", s.adapter_key);
        store.encoder_modes.insert(s.adapter_key.clone(), mode);
        let _ = store.save();
    }
}

fn video_of(
    req: &HostReq,
    target: CaptureTarget,
    snap: Option<&RoomSnapshot>,
    learned_modes: Vec<(String, arca_engine::EncoderMode)>,
) -> VideoSettings {
    VideoSettings {
        learned_modes,
        target,
        codec: pick_safe_codec(&req.codec, snap),
        max_height: req.height,
        fps: req.fps,
        bitrate_kbps: req.bitrate_kbps.clamp(500, 50_000),
        show_cursor: req.show_cursor,
    }
}

fn friendly_title(t: &CaptureTarget) -> String {
    let s = match t {
        CaptureTarget::Monitor { .. } => "Tela inteira".to_string(),
        CaptureTarget::Window { title, .. } => title.clone(),
        CaptureTarget::Camera { name, .. } => name.clone(),
    };
    s.chars().take(80).collect()
}

#[tauri::command]
pub async fn start_host(app: AppHandle, state: State<'_, AppState>, req: HostReq) -> CmdResult<()> {
    if state.host.lock().unwrap().is_some() {
        return Err("você já está transmitindo".into());
    }

    // Se ainda não estamos numa sala, abre automaticamente nossa própria sala compartilhada!
    let in_client_room = state.room_client.lock().unwrap().is_some();
    if !state.room_host.is_open() && !in_client_room {
        let contacts: Vec<EndpointId> = state.store.lock().unwrap().contacts.iter().filter_map(|c| c.id.parse().ok()).collect();
        state.room_host.set_contacts(contacts);
        state.room_host.set_password(req.password.clone());
        state.room_host.open(policy_of(&req.policy));
        crate::room_extra::reset(&state, true);
        *state.room_snap.lock().unwrap() = Some(state.room_host.snapshot());
    }
    let locked = if state.room_host.is_open() {
        state.room_host.has_password()
    } else {
        state.room_locked.load(Ordering::Acquire)
    };

    // Valida limite de 2 transmissões simultâneas na sala.
    let snap_opt = state.room_snap.lock().unwrap().clone();
    if let Some(snap) = &snap_opt {
        let my_bytes = *state.ep.id().as_bytes();
        let active_others = snap.streams.iter().filter(|s| s.streamer_id != my_bytes).count();
        if active_others >= MAX_ROOM_STREAMS {
            return Err(format!("Já existem {MAX_ROOM_STREAMS} pessoas transmitindo nesta sala."));
        }
    }

    let target = find_target(&req.target_id)?;
    let title = friendly_title(&target);
    let cfg = HostConfig {
        title: title.clone(),
        video: video_of(&req, target.clone(), snap_opt.as_ref(), learned_modes(&state)),
        audio: audio_of(&req),
    };
    let media = state.media.clone();
    media.reset_session();
    media.set_policy(policy_of(&req.policy));
    media.set_max_direct(req.max_direct.clamp(1, 20));
    media.set_room_only(locked);
    media.set_contacts(state.store.lock().unwrap().contacts.iter().filter_map(|c| c.id.parse().ok()));
    if let Some(snap) = &snap_opt {
        let ids: Vec<EndpointId> = snap.members.iter().filter_map(|m| EndpointId::from_bytes(&m.id).ok()).collect();
        media.set_room_members(ids);
    }

    let session = tauri::async_runtime::spawn_blocking(move || HostSession::start(cfg, media))
        .await
        .map_err(err)?
        .map_err(|e| format!("{e:#}"))?;

    *state.host.lock().unwrap() = Some(session);
    *state.host_title.lock().unwrap() = title.clone();
    *state.host_target.lock().unwrap() = Some(target);
    state.hosting.store(true, Ordering::Release);

    let _ = crate::overlay::ensure_created(&app);
    crate::tray::set_live(&app, true, &title);
    state.sync_my_stream_to_room();
    crate::room_extra::announce_marks_allowed(&state);
    Ok(())
}

#[tauri::command]
pub async fn update_host(state: State<'_, AppState>, req: HostReq) -> CmdResult<()> {
    // A fonte atual vale mesmo que não apareça mais na lista (janela minimizada ou fechada): quem só quer
    // mudar o áudio não pode ser barrado por ela.
    let current = state.host_target.lock().unwrap().clone();
    let same_source = current.as_ref().is_some_and(|t| target_id(t) == req.target_id);
    let target = match current {
        Some(t) if same_source => t,
        _ => find_target(&req.target_id)?,
    };
    let title = friendly_title(&target);
    let pol = policy_of(&req.policy);
    state.media.set_policy(pol);
    if state.room_host.is_open() {
        state.room_host.set_policy(pol);
    }
    state.media.set_max_direct(req.max_direct.clamp(1, 20));
    let audio = audio_of(&req);
    let snap_opt = state.room_snap.lock().unwrap().clone();
    let video = video_of(&req, target.clone(), snap_opt.as_ref(), learned_modes(&state));
    {
        let guard = state.host.lock().unwrap();
        let h = guard.as_ref().ok_or("não está transmitindo")?;
        // Primeiro o áudio: se um app fechou no meio do caminho, avisa antes de mexer no vídeo.
        h.set_audio(audio).map_err(|e| format!("{e:#}"))?;
        // Reabrir a captura pisca a imagem de quem assiste: só quando algo do vídeo mudou.
        let now = h.video_settings();
        let video_changed = !same_source
            || (now.codec, now.max_height, now.fps, now.show_cursor) != (video.codec, video.max_height, video.fps, video.show_cursor)
            || h.stats().error.is_some();
        if video_changed {
            h.reconfigure_video(video, title.clone());
        } else if now.bitrate_kbps != video.bitrate_kbps {
            h.set_bitrate(video.bitrate_kbps);
        }
    }
    *state.host_title.lock().unwrap() = title;
    *state.host_target.lock().unwrap() = Some(target);
    state.sync_my_stream_to_room();
    Ok(())
}

/// Encerra APENAS a nossa transmissão de tela (mantendo você e seus amigos dentro da sala!).
#[tauri::command]
pub async fn stop_host(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    stop_host_internal(&app, &state).await
}

async fn stop_host_internal(app: &AppHandle, state: &AppState) -> CmdResult<()> {
    state.hosting.store(false, Ordering::Release);
    *state.host_target.lock().unwrap() = None;
    let session = state.host.lock().unwrap().take();
    if let Some(s) = session {
        tauri::async_runtime::spawn_blocking(move || drop(s)).await.map_err(err)?;
    }
    crate::overlay::destroy(app);
    crate::marks::destroy(app);
    crate::tray::set_live(app, false, "");
    state.sync_my_stream_to_room();
    Ok(())
}

// ----- Prévia em Tempo Real 60 FPS no Host (WebCodecs zero-copy) -----

struct PreviewChannelSink {
    video: Channel<Response>,
    events: Channel<Value>,
}

impl HostPreviewSink for PreviewChannelSink {
    fn info(&self, v: &VideoInfo) {
        let _ = self.events.send(json!({
            "type": "info",
            "title": "Sua transmissão",
            "video": {
                "codec": format!("{:?}", v.codec),
                "width": v.width,
                "height": v.height,
                "fps": v.fps,
                "bitrateKbps": v.bitrate_kbps,
                "encoder": v.encoder,
            },
            "audio": null,
        }));
    }

    fn frame(&self, h: &VideoHeader, data: &[u8]) {
        let mut buf = Vec::with_capacity(18 + data.len());
        buf.push(h.keyframe as u8);
        buf.push(h.layer);
        buf.extend_from_slice(&h.pts_us.to_le_bytes());
        buf.extend_from_slice(&h.seq.to_le_bytes());
        buf.extend_from_slice(data);
        let _ = self.video.send(Response::new(buf));
    }
}

/// Assinatura atual da prévia. Um `stop` atrasado de um bloco de prévia antigo (remontagem do React)
/// não pode desligar a assinatura nova: só para quem tem o mesmo token.
static PREVIEW_TOKEN: Mutex<u64> = Mutex::new(0);

#[tauri::command]
pub fn subscribe_host_preview(state: State<'_, AppState>, video: Channel<Response>, events: Channel<Value>, token: Option<u64>) {
    if let Some(h) = state.host.lock().unwrap().as_ref() {
        *PREVIEW_TOKEN.lock().unwrap() = token.unwrap_or(0);
        h.set_preview(Some(Arc::new(PreviewChannelSink { video, events })));
    }
}

#[tauri::command]
pub fn stop_host_preview(state: State<'_, AppState>, token: Option<u64>) {
    if let Some(t) = token {
        if *PREVIEW_TOKEN.lock().unwrap() != t {
            return;
        }
    }
    if let Some(h) = state.host.lock().unwrap().as_ref() {
        h.set_preview(None);
    }
}

#[tauri::command]
pub fn request_preview_keyframe(state: State<'_, AppState>) {
    if let Some(h) = state.host.lock().unwrap().as_ref() {
        h.request_preview_keyframe();
    }
}

/// Nome da qualidade na UI (`Quality` em `api.ts`) para cada camada de vídeo.
fn layer_quality(layer: u8) -> &'static str {
    match layer {
        arca_proto::LAYER_ECONOMY => "economy",
        arca_proto::LAYER_MEDIUM => "medium",
        _ => "original",
    }
}

fn quality_layer(quality: &str) -> u8 {
    match quality {
        "economy" => arca_proto::LAYER_ECONOMY,
        "medium" => arca_proto::LAYER_MEDIUM,
        _ => arca_proto::LAYER_ORIGINAL,
    }
}

fn member_json(m: &Member, names: &std::collections::HashMap<[u8; 32], String>) -> Value {
    json!({
        "id": EndpointId::from_bytes(&m.id).map(|i| i.to_string()).unwrap_or_default(),
        "name": m.name,
        "color": m.color,
        "via": m.via.and_then(|v| names.get(&v).cloned()),
        "quality": layer_quality(m.layer),
        "direct": m.direct_path,
        "rttMs": m.rtt_ms,
    })
}

fn members_json(members: &[Member]) -> Vec<Value> {
    let names: std::collections::HashMap<[u8; 32], String> = members.iter().map(|m| (m.id, m.name.clone())).collect();
    members.iter().map(|m| member_json(m, &names)).collect()
}

#[tauri::command]
pub fn host_status(state: State<'_, AppState>) -> Option<Value> {
    let host = state.host.lock().unwrap();
    let h = host.as_ref()?;
    let s = h.stats();
    remember_encoder_mode(&state, &s);
    let members = state.media.members();
    let vstats = state.media.viewer_stats();
    let kbps_by_id: std::collections::HashMap<String, (u32, u64, bool)> = vstats
        .iter()
        .filter_map(|v| v.id.map(|id| (id.to_string(), (v.received_kbps, v.dropped_frames, v.relay_blocked))))
        .collect();
    let direct_count = state.media.viewer_count();
    let orig_direct = vstats.iter().filter(|v| v.layer == 0 && !v.relay_blocked).count();
    let eco_direct = vstats.iter().filter(|v| v.layer == arca_proto::LAYER_ECONOMY && !v.relay_blocked).count();
    let mid_direct = vstats.iter().filter(|v| v.layer == arca_proto::LAYER_MEDIUM && !v.relay_blocked).count();

    Some(json!({
        "title": state.host_title.lock().unwrap().clone(),
        "width": s.width, "height": s.height, "encoder": s.encoder, "encoderMode": s.encoder_mode.as_str(), "fps": s.fps, "sourceFps": s.source_fps,
        "kbps": s.kbps, "targetKbps": s.target_kbps, "effectiveKbps": s.effective_kbps, "abrActive": s.abr_active,
        "encodeMs": s.encode_ms, "keyframes": s.keyframes,
        "economyActive": s.economy_active, "economyKbps": s.economy_kbps,
        "mediumActive": s.medium_active, "mediumKbps": s.medium_kbps,
        "error": s.error, "errorKind": s.error_kind, "sourcePaused": s.source_paused,
        "audio": s.audio_peaks.iter().map(|(n, p)| json!({"name": n, "peak": p})).collect::<Vec<_>>(),
        "members": members_json(&members).into_iter().map(|mut m| {
            if let Some((kbps, dropped, blocked)) = m["id"].as_str().and_then(|id| kbps_by_id.get(id)) {
                m["kbps"] = json!(kbps);
                m["dropped"] = json!(dropped);
                m["relayBlocked"] = json!(blocked);
            }
            m
        }).collect::<Vec<_>>(),
        "directCount": direct_count,
        "uploadKbps": s.kbps as usize * orig_direct + s.economy_kbps as usize * eco_direct + s.medium_kbps as usize * mid_direct,
        "pending": state.all_pending_requests().iter().map(|p| json!({"id": p.id.to_string(), "name": p.name, "color": p.color})).collect::<Vec<_>>(),
        "policy": policy_str(state.media.policy()),
        "maxDirect": state.media.max_direct(),
    }))
}

#[tauri::command]
pub fn set_host_bitrate(state: State<'_, AppState>, kbps: u32) {
    if let Some(h) = state.host.lock().unwrap().as_ref() {
        h.set_bitrate(kbps.clamp(500, 50_000));
    }
}

#[tauri::command]
pub fn set_source_gain(state: State<'_, AppState>, name: String, gain: f32) {
    if let Some(h) = state.host.lock().unwrap().as_ref() {
        h.set_gain(&name, gain);
    }
}

#[tauri::command]
pub fn respond_join(state: State<'_, AppState>, id: String, accept: bool) -> CmdResult<()> {
    let id: EndpointId = id.parse().map_err(err)?;
    state.room_host.respond(id, accept);
    state.media.respond(id, accept);
    Ok(())
}

#[tauri::command]
pub fn kick(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let id: EndpointId = id.parse().map_err(err)?;
    state.room_host.kick(id);
    state.media.kick(id);
    Ok(())
}

// ------------------------------------------------------------------ assistir (suporta 1 ou 2 streams simultâneos!)

struct ChannelSink {
    video: Channel<Response>,
    events: Channel<Value>,
}

impl VideoSink for ChannelSink {
    fn info(&mut self, info: &Control) {
        if let Control::StreamInfo { video, audio, title } = info {
            let _ = self.events.send(json!({
                "type": "info",
                "title": title,
                "video": video.as_ref().map(|v| json!({
                    "codec": format!("{:?}", v.codec), "width": v.width, "height": v.height, "fps": v.fps,
                    "bitrateKbps": v.bitrate_kbps, "encoder": v.encoder
                })),
                "audio": audio.as_ref().map(|a| json!({"sources": a.sources, "bitrateKbps": a.bitrate_kbps})),
            }));
        }
    }

    fn frame(&mut self, h: &VideoHeader, data: &Bytes) {
        let mut buf = Vec::with_capacity(18 + data.len());
        buf.push(h.keyframe as u8);
        buf.push(h.layer);
        buf.extend_from_slice(&h.pts_us.to_le_bytes());
        buf.extend_from_slice(&h.seq.to_le_bytes());
        buf.extend_from_slice(data);
        let _ = self.video.send(Response::new(buf));
    }

    fn ended(&mut self, reason: &str) {
        let _ = self.events.send(json!({ "type": "ended", "reason": reason }));
    }

    fn pending(&mut self) {
        let _ = self.events.send(json!({ "type": "pending" }));
    }

    fn roster(&mut self, members: &[Member]) {
        let _ = self.events.send(json!({ "type": "roster", "members": members_json(members) }));
    }
}

#[tauri::command]
pub async fn watch(
    state: State<'_, AppState>,
    code: String,
    quality: Option<String>,
    video: Channel<Response>,
    events: Channel<Value>,
) -> CmdResult<()> {
    let host = crate::code::decode(&code).map_err(err)?;
    if host == state.ep.id() {
        return Err("esse é o seu próprio código".into());
    }
    let generation = state.watch_gen.fetch_add(1, Ordering::AcqRel) + 1;
    let old = state.viewers.lock().unwrap().remove(&host);
    if let Some(prev) = old {
        if let Some(r) = &prev.relay {
            r.end("repassador reconectando");
        }
        drop(prev);
    }

    let (nick, color) = {
        let s = state.store.lock().unwrap();
        (s.profile.nick.clone(), s.profile.color.clone())
    };
    let slots = AUTO_RELAY_SLOTS;
    let decoders = state.decoders.lock().unwrap().clone();
    let layer = quality_layer(quality.as_deref().unwrap_or("original"));
    let relay = (slots > 0 && layer == arca_proto::LAYER_ORIGINAL).then(|| {
        let (r, _ev) = MediaHost::new(state.ep.id(), false);
        r.set_max_direct(slots as usize);
        r
    });
    let sink = ChannelSink { video, events };
    let opts = WatchOptions { name: nick, color, layer, decoders };
    let session = ViewerSession::start(&state.ep, host, opts, sink, relay.clone())
        .await
        .map_err(|e| format!("{e:#}"))?;

    let mut viewers = state.viewers.lock().unwrap();
    if viewers.get(&host).is_some_and(|e| e.generation > generation) {
        return Ok(());
    }
    viewers.insert(host, ViewerEntry { generation, session, relay });
    Ok(())
}

/// Troca `ORIGINAL` / `720p` / `480p` ao vivo na mesma conexão QUIC. Devolve `true` se trocou sem reconectar.
#[tauri::command]
pub fn set_watch_quality(state: State<'_, AppState>, code: String, quality: String) -> CmdResult<bool> {
    let host = crate::code::decode(&code).map_err(err)?;
    let layer = quality_layer(&quality);
    let viewers = state.viewers.lock().unwrap();
    let Some(entry) = viewers.get(&host) else { return Ok(false) };
    Ok(entry.session.set_layer(layer))
}

pub fn stop_all_watches(state: &AppState) {
    state.watch_gen.fetch_add(1, Ordering::AcqRel);
    let drained: Vec<_> = state.viewers.lock().unwrap().drain().collect();
    for (_, entry) in drained {
        if let Some(r) = &entry.relay {
            r.end("repassador saiu");
        }
    }
}

#[tauri::command]
pub fn stop_watch(state: State<'_, AppState>, code: Option<String>) {
    if let Some(c) = code {
        if let Ok(host) = crate::code::decode(&c) {
            if let Some(entry) = state.viewers.lock().unwrap().remove(&host) {
                if let Some(r) = &entry.relay {
                    r.end("repassador saiu");
                }
            }
        }
    } else {
        stop_all_watches(&state);
    }
}

#[tauri::command]
pub fn viewer_status(state: State<'_, AppState>, code: Option<String>) -> Option<Value> {
    let viewers = state.viewers.lock().unwrap();
    let entry = match code.and_then(|c| crate::code::decode(&c).ok()) {
        Some(host) => viewers.get(&host)?,
        None => viewers.values().next()?,
    };
    let s = entry.session.stats();
    Some(json!({
        "connected": s.connected, "direct": s.direct, "relayBlocked": s.relay_blocked,
        "rttMs": s.rtt_ms, "fps": s.fps, "kbps": s.kbps,
        "videoLatencyMs": s.video_latency_ms, "audioBufferMs": s.audio_buffer_ms,
        "viaRelay": s.via_relay, "relayingTo": s.relaying_to, "quality": layer_quality(s.layer),
        "autoLayer": s.auto_layer, "smoothMs": s.smooth_ms, "reconnecting": s.reconnecting,
        "audioLost": s.audio_lost, "audioRecovered": s.audio_recovered, "ended": s.ended,
    }))
}

#[tauri::command]
pub fn set_volume(state: State<'_, AppState>, volume: f32, code: Option<String>) {
    let vol = volume.clamp(0.0, 2.0);
    let viewers = state.viewers.lock().unwrap();
    if let Some(host) = code.and_then(|c| crate::code::decode(&c).ok()) {
        if let Some(e) = viewers.get(&host) {
            e.session.set_volume(vol);
        }
    } else {
        for e in viewers.values() {
            e.session.set_volume(vol);
        }
    }
}

#[tauri::command]
pub fn request_keyframe(state: State<'_, AppState>, code: Option<String>) {
    let viewers = state.viewers.lock().unwrap();
    if let Some(host) = code.and_then(|c| crate::code::decode(&c).ok()) {
        if let Some(e) = viewers.get(&host) {
            e.session.request_keyframe();
        }
    } else {
        for e in viewers.values() {
            e.session.request_keyframe();
        }
    }
}

// ------------------------------------------------------------------ contatos e ajustes

/// Quantos amigos cada espectador repassa. Não é opção do usuário (v0.5.0): a sala é uma árvore e, se
/// ninguém repassar, todo o upload cai em quem transmite. Quem não serve de ponte fica de fora
/// sozinho: espectador em 480p não recebe filhos e quem não tem caminho direto não vira candidato.
pub const AUTO_RELAY_SLOTS: u8 = 2;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactDto {
    id: String,
    code: String,
    nick: String,
    color: String,
    online: bool,
    /// Adicionado por nós e ainda sem resposta (o outro nunca esteve conectado conosco).
    pending: bool,
    /// O outro está online e recebeu nosso pedido, mas ainda não aceitou.
    awaiting: bool,
    /// Status escolhido pelo amigo; vazio = offline ou versão antiga, sem status nem mensagens.
    availability: Option<arca_proto::Availability>,
    live: Option<String>,
    room_code: Option<String>,
    viewers: u32,
    streams: u8,
    direct: bool,
}

#[tauri::command]
pub fn list_contacts(state: State<'_, AppState>) -> Vec<ContactDto> {
    let snap = state.presence.snapshot();
    state
        .store
        .lock()
        .unwrap()
        .contacts
        .iter()
        .map(|c| {
            let id: Option<EndpointId> = c.id.parse().ok();
            let p = id.and_then(|id| snap.get(&id).cloned()).unwrap_or_default();
            let (live, room_code, viewers, streams) = match &p.status {
                Some(arca_proto::PeerStatus::Live { room_id, title, viewers, streams }) => {
                    let rc = EndpointId::from_bytes(room_id).ok().map(|rid| crate::code::encode(&rid));
                    (Some(title.clone()), rc, *viewers, *streams)
                }
                _ => (None, None, 0, 0),
            };
            let profile = p.profile.clone();
            ContactDto {
                id: c.id.clone(),
                code: id.map(|i| crate::code::encode(&i)).unwrap_or_default(),
                nick: profile.as_ref().map(|x| x.nick.clone()).unwrap_or_else(|| c.nick.clone()),
                color: profile.as_ref().map(|x| x.color.clone()).unwrap_or_else(|| c.color.clone()),
                online: p.online,
                pending: !c.confirmed && !p.online,
                awaiting: p.awaiting && !p.online,
                availability: p.availability.filter(|_| p.online),
                live,
                room_code,
                viewers,
                streams,
                direct: p.direct,
            }
        })
        .collect()
}

fn sync_contacts(state: &AppState, store: &crate::store::Store) {
    let ids: Vec<EndpointId> = store.contacts.iter().filter_map(|c| c.id.parse().ok()).collect();
    state.presence.set_contacts(ids.clone());
    state.media.set_contacts(ids.clone());
    state.room_host.set_contacts(ids);
}

#[tauri::command]
pub fn add_contact(state: State<'_, AppState>, code: String, nick: Option<String>) -> CmdResult<()> {
    let id = crate::code::decode(&code).map_err(err)?;
    if id == state.ep.id() {
        return Err("esse é o seu próprio código".into());
    }
    // Cada vez que a pessoa é adicionada é um pedido novo: se ela já recusou um, este volta a aparecer.
    let request = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(1);
    let connected = state.presence.snapshot().get(&id).is_some_and(|p| p.connected);
    let mut store = state.store.lock().unwrap();
    if let Some(c) = store.contacts.iter_mut().find(|c| c.id == id.to_string()) {
        if connected {
            return Err(format!("{} já é seu contato", c.nick));
        }
        c.request = request;
    } else {
        // Se essa pessoa já tinha nos mandado um pedido, adicionar de volta é aceitar.
        let req = state.friend_requests.lock().unwrap().iter().find(|r| r.id == id.to_string()).cloned();
        let nick = nick.filter(|n| !n.trim().is_empty());
        store.contacts.push(Contact {
            id: id.to_string(),
            nick: nick
                .or_else(|| req.as_ref().map(|r| r.nick.clone()))
                .unwrap_or_else(|| format!("Contato {}", &id.to_string()[..6])),
            color: req.as_ref().map(|r| r.color.clone()).unwrap_or_else(|| "#8A8F98".into()),
            confirmed: false,
            request,
        });
    }
    store.forgive(&id.to_string());
    store.save().map_err(err)?;
    state.friend_requests.lock().unwrap().retain(|r| r.id != id.to_string());
    sync_contacts(&state, &store);
    state.presence.request_contact(id, request);
    Ok(())
}

// ------------------------------------------------------------------ log e diagnóstico

/// Erros e avisos da interface (decodificador de vídeo, prévia, etc.) vão para o mesmo log do motor.
#[tauri::command]
pub fn log_ui(level: String, message: String) {
    let message: String = message.chars().take(2000).collect();
    match level.as_str() {
        "error" => tracing::error!(target: "ui", "{message}"),
        "warn" => tracing::warn!(target: "ui", "{message}"),
        _ => tracing::info!(target: "ui", "{message}"),
    }
}

/// Relatório para colar no Discord quando algo não funciona: versão, Windows, placas de vídeo,
/// encoders, estado da transmissão e o final do log.
#[tauri::command]
pub async fn diagnostics(state: State<'_, AppState>, ui: Option<String>) -> CmdResult<String> {
    let host = state.host.lock().unwrap().as_ref().map(|h| h.stats());
    let viewers: Vec<String> = state
        .viewers
        .lock()
        .unwrap()
        .iter()
        .map(|(id, e)| {
            let s = e.session.stats();
            format!(
                "assistindo {}: {} · rtt {:.0} ms · {:.0} fps · {} kbps · camada {} · direto={} · folga {:.0} ms · áudio perdido {}",
                id.fmt_short(),
                if s.connected { "conectado" } else { "desconectado" },
                s.rtt_ms,
                s.fps,
                s.kbps,
                layer_quality(s.layer),
                s.direct,
                s.smooth_ms,
                s.audio_lost
            )
        })
        .collect();
    let (gpus, encoders) = tauri::async_runtime::spawn_blocking(|| {
        let gpus = arca_capture::video::describe_adapters();
        let encoders = arca_codec::list_encoders()
            .map(|l| {
                l.iter()
                    .map(|e| format!("{} {} ({})", e.codec.name(), e.name, if e.hardware { "hardware" } else { "software" }))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|e| vec![format!("erro listando encoders: {e:#}")]);
        (gpus, encoders)
    })
    .await
    .map_err(err)?;

    let mut r = String::new();
    r.push_str(&format!("ArcaCast {} · Windows {}\n", env!("CARGO_PKG_VERSION"), crate::logging::windows_version()));
    r.push_str("\n[Placas de vídeo]\n");
    for g in gpus {
        r.push_str(&format!("- {g}\n"));
    }
    r.push_str("\n[Encoders]\n");
    for e in encoders {
        r.push_str(&format!("- {e}\n"));
    }
    r.push_str("\n[Transmissão]\n");
    match host {
        Some(s) => r.push_str(&format!(
            "- {}x{} · encoder {} ({}) · {:.0} de {:.0} fps · {} kbps · encode {:.1} ms · erro: {}\n",
            s.width,
            s.height,
            s.encoder,
            s.encoder_mode,
            s.fps,
            s.source_fps,
            s.kbps,
            s.encode_ms,
            s.error.as_deref().unwrap_or("nenhum")
        )),
        None => r.push_str("- não está transmitindo\n"),
    }
    for v in viewers {
        r.push_str(&format!("- {v}\n"));
    }
    if let Some(ui) = ui.filter(|u| !u.is_empty()) {
        r.push_str("\n[Interface]\n");
        r.push_str(&ui);
        r.push('\n');
    }
    r.push_str("\n[Log]\n");
    r.push_str(&crate::logging::tail(150));
    Ok(r)
}

/// Abre Configurações > Privacidade e segurança > Câmera (aviso de câmera bloqueada).
#[tauri::command]
pub fn open_camera_privacy() {
    let _ = std::process::Command::new("explorer").arg("ms-settings:privacy-webcam").spawn();
}

#[tauri::command]
pub fn open_logs() {
    let _ = std::fs::create_dir_all(crate::logging::log_dir());
    let _ = std::process::Command::new("explorer").arg(crate::logging::log_dir()).spawn();
}

// ------------------------------------------------------------------ atualizações (GitHub Releases)

#[tauri::command]
pub async fn check_update(app: AppHandle) -> CmdResult<Option<crate::updater::UpdateInfo>> {
    crate::updater::check(&app).await
}

#[tauri::command]
pub async fn install_update(app: AppHandle, on_event: Channel<crate::updater::UpdateEvent>) -> CmdResult<()> {
    let res = crate::updater::install(&app, &on_event).await;
    if let Err(e) = &res {
        let _ = on_event.send(crate::updater::UpdateEvent::Error { message: e.clone() });
    }
    res
}

#[tauri::command]
pub fn get_auto_update(state: State<'_, AppState>) -> bool {
    state.store.lock().unwrap().auto_update
}

#[tauri::command]
pub fn set_auto_update(state: State<'_, AppState>, enabled: bool) -> CmdResult<()> {
    let mut store = state.store.lock().unwrap();
    store.auto_update = enabled;
    store.save().map_err(err)
}

#[tauri::command]
pub fn list_friend_requests(state: State<'_, AppState>) -> Vec<crate::state::FriendRequestEvent> {
    state.friend_requests.lock().unwrap().clone()
}

/// Aceitar = adicionar de volta (os dois passam a se ver). Recusar = este pedido não volta; se a pessoa
/// pedir de novo, volta.
#[tauri::command]
pub fn respond_friend_request(state: State<'_, AppState>, id: String, accept: bool) -> CmdResult<()> {
    let req = state.friend_requests.lock().unwrap().iter().find(|r| r.id == id).cloned();
    if accept {
        let code = req.map(|r| r.code).ok_or("esse pedido não existe mais")?;
        return add_contact(state, code, None);
    }
    state.friend_requests.lock().unwrap().retain(|r| r.id != id);
    let mut store = state.store.lock().unwrap();
    store.refuse(&id, req.and_then(|r| r.request), true);
    store.save().map_err(err)
}

#[tauri::command]
pub fn remove_contact(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let last = id.parse::<EndpointId>().ok().and_then(|id| state.presence.snapshot().get(&id)?.request);
    let mut store = state.store.lock().unwrap();
    store.contacts.retain(|c| c.id != id);
    // O ArcaCast da pessoa continua nos procurando: sem isto ela voltaria na hora como pedido de amizade.
    store.refuse(&id, last, false);
    state.chats.lock().unwrap().remove(&id);
    store.save().map_err(err)?;
    sync_contacts(&state, &store);
    Ok(())
}

#[tauri::command]
pub fn show_main(app: AppHandle) {
    crate::tray::show_main(&app);
}

#[tauri::command]
pub fn get_close_action(state: State<'_, AppState>) -> CloseAction {
    state.store.lock().unwrap().close_action
}

#[tauri::command]
pub fn set_close_action(state: State<'_, AppState>, action: CloseAction) -> CmdResult<()> {
    let mut store = state.store.lock().unwrap();
    store.close_action = action;
    store.save().map_err(err)?;
    Ok(())
}

#[tauri::command]
pub fn hide_to_tray(app: AppHandle, state: State<'_, AppState>) {
    if let Some(h) = state.host.lock().unwrap().as_ref() {
        h.set_preview(None);
    }
    let _ = app.emit("window-visibility", false);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}
