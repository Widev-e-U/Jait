//! Tauri shell layer (feature-gated): commands + sink installation.
//!
//! Security note: the main-window capability grants this app's custom Tauri
//! commands. `desktop_ipc` also re-enforces the preload shim's channel
//! allow-list before touching glue, because one permitted funnel command must
//! not expose arbitrary glue operations.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tauri::{
    menu::{MenuBuilder, MenuItemBuilder, Submenu},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder, Window,
};

use jait_desktop_glue::{HostSink, HostState};

use crate::gateway_host::GatewayHost;
use crate::hosting::{
    desktop_gateway_configure, desktop_gateway_restart_app, desktop_gateway_status, DesktopGateway,
};
use crate::translate_glue_event;

// Updater commands live in `updater.rs`. The fns are imported for
// `generate_handler!`; the generated `__cmd__`/`__tauri_command_name_`
// macros reach this module via `#[macro_use]` on `pub mod updater` in
// lib.rs (declared before `shell`), since rustc forbids importing
// macro-expanded macro_export macros by absolute path.
use crate::updater::{self, desktop_update_check, desktop_update_download, desktop_update_install};

/// First-launch login-item takeover (adopt the legacy desktop shell install's autostart).
pub mod login_item;

#[cfg(windows)]
mod resource_worker;
#[cfg(windows)]
use resource_worker::ResourceWorker;

/// Glue host shared between the setup hook (sink installation) and commands.
pub struct GlueHost(pub Arc<HostState>);
#[derive(Default)]
struct PendingNotification(Mutex<Option<Value>>);
fn receive_notification_args(app: &AppHandle, args: &[String]) -> bool {
    for arg in args {
        if let Some(activation) = crate::notification::activation_from_arg(arg) {
            *app.state::<PendingNotification>().0.lock() = Some(activation.clone());
            show_main_window(app);
            let _ = app.emit("notification-open", activation);
            return true;
        }
    }
    false
}

#[tauri::command]
fn desktop_meeting_playback(
    action: crate::meeting_audio::PlaybackAction,
    state: State<'_, crate::meeting_audio::MeetingPlayback>,
) -> Result<String, String> {
    state.handle(action)
}

#[tauri::command]
fn desktop_open_meeting_note(app: AppHandle, note_url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let url = url::Url::parse(&note_url).map_err(|_| "Invalid Obsidian note link.")?;
    if url.scheme() != "obsidian" || url.host_str() != Some("open") {
        return Err("Invalid Obsidian note link.".into());
    }
    app.opener().open_url(url.as_str(), None::<&str>)
        .map_err(|_| "Obsidian could not open the note on this device.".into())
}

const MEETING_WINDOW: &str = "meeting-recorder";
const MEETING_CHAT_WINDOW: &str = "meeting-chat";
const MEETING_CHAT_WIDTH: f64 = 380.0;

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum MeetingWindowAction {
    Prepare,
    Show,
    Hide,
    ShowChat,
    HideChat,
    Message,
}

fn attach_meeting_chat(app: &AppHandle) -> Result<(), String> {
    let (Some(recorder), Some(chat)) = (
        app.get_webview_window(MEETING_WINDOW),
        app.get_webview_window(MEETING_CHAT_WINDOW),
    ) else {
        return Ok(());
    };
    let scale = recorder.scale_factor().map_err(|error| error.to_string())?;
    let position = recorder
        .outer_position()
        .map_err(|error| error.to_string())?;
    let size = recorder.outer_size().map_err(|error| error.to_string())?;
    // outer_position/outer_size and monitor geometry are physical pixels;
    // set_position below takes logical coordinates, so convert by scale.
    let mut x = (position.x as f64 + size.width as f64) / scale + 8.0;
    let y = position.y as f64 / scale;
    if let Ok(Some(monitor)) = recorder.current_monitor() {
        let monitor_position = monitor.position();
        let monitor_size = monitor.size();
        let monitor_x = monitor_position.x as f64 / scale;
        let max_x = (monitor_position.x as f64 + monitor_size.width as f64) / scale - MEETING_CHAT_WIDTH;
        if max_x >= monitor_x {
            x = x.min(max_x);
        }
    }
    chat.set_position(tauri::LogicalPosition::new(x, y))
        .map_err(|error| error.to_string())
}

fn hide_meeting_windows(app: &AppHandle) -> Result<(), String> {
    for label in [MEETING_WINDOW, MEETING_CHAT_WINDOW] {
        if let Some(window) = app.get_webview_window(label) {
            window.hide().map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

const MEETING_WINDOW_BRIDGE: &str = r#"
window.jaitMeetingWindow = Object.freeze({
  startDrag: () => window.__TAURI_INTERNALS__.invoke('window_start_drag'),
  send: message => window.__TAURI_INTERNALS__.invoke('desktop_meeting_window', { action: 'message', message })
});
"#;

#[tauri::command]
async fn desktop_meeting_window(
    app: AppHandle,
    window: Window,
    action: MeetingWindowAction,
    message: Option<Value>,
) -> Result<(), String> {
    let label = window.label();
    if matches!(action, MeetingWindowAction::Message) {
        let message = message.ok_or("Missing meeting window message.")?;
        let kind = message.get("type").and_then(Value::as_str);
        let target = match (label, kind) {
            ("main", Some("connect" | "reset" | "state")) => MEETING_WINDOW,
            ("main", Some("chatConnect" | "chatReset" | "chatState")) => MEETING_CHAT_WINDOW,
            (MEETING_WINDOW, Some("ready" | "action")) => "main",
            (MEETING_CHAT_WINDOW, Some("chatReady" | "action")) => "main",
            _ => return Err("Invalid meeting window message.".into()),
        };
        if let Some(peer) = app.get_webview_window(target) {
            // Serialize the payload as a JSON string (including any transcript
            // text). The evaluated code only dispatches this fixed DOM event.
            let payload = serde_json::to_string(&message.to_string())
                .map_err(|error| error.to_string())?;
            peer.eval(format!(
                "window.dispatchEvent(new CustomEvent('jait:meeting-window', {{ detail: JSON.parse({payload}) }}));"
            ))
            .map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    if label != "main" {
        return Err("Only the main window can manage the meeting recorder.".into());
    }
    match action {
        MeetingWindowAction::Prepare => {
            for (label, title, width, chat) in [
                (MEETING_WINDOW, "Meeting recorder", 620.0, false),
                (MEETING_CHAT_WINDOW, "Meeting chat", MEETING_CHAT_WIDTH, true),
            ] {
                if app.get_webview_window(label).is_some() {
                    continue;
                }
                let target = web_url(&gateway_url());
                let external = match &target {
                    WebviewUrl::External(url) => Some(url.clone()),
                    _ => None,
                };
                let mut builder = WebviewWindowBuilder::new(&app, label, target)
                    .title(title)
                    .inner_size(width, 480.0)
                    .min_inner_size(350.0, 300.0)
                    .visible(false)
                    .decorations(false)
                    .always_on_top(true)
                    .skip_taskbar(true)
                    .maximizable(false)
                    .minimizable(false)
                    .closable(false)
                    .disable_drag_drop_handler()
                    .on_navigation(move |url| match &external {
                        Some(entry) => url == entry,
                        None => matches!(
                            (url.scheme(), url.host_str()),
                            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
                        ) && url.port().is_none() && matches!(url.path(), "/" | "/index.html"),
                    })
                    .initialization_script(MEETING_WINDOW_BRIDGE);
                if chat {
                    builder = builder.initialization_script("window.__JAIT_MEETING_CHAT__ = true;");
                } else {
                    builder = builder.center();
                }
                builder.build().map_err(|error| error.to_string())?;
            }
            attach_meeting_chat(&app)?;
            Ok(())
        }
        MeetingWindowAction::Show => {
            if let Some(meeting) = app.get_webview_window(MEETING_WINDOW) {
                meeting.show().map_err(|error| error.to_string())?;
                meeting.set_focus().map_err(|error| error.to_string())?;
            }
            Ok(())
        }
        MeetingWindowAction::Hide => hide_meeting_windows(&app),
        MeetingWindowAction::ShowChat => {
            attach_meeting_chat(&app)?;
            if let Some(chat) = app.get_webview_window(MEETING_CHAT_WINDOW) {
                chat.show().map_err(|error| error.to_string())?;
                chat.set_focus().map_err(|error| error.to_string())?;
            }
            Ok(())
        }
        MeetingWindowAction::HideChat => {
            if let Some(chat) = app.get_webview_window(MEETING_CHAT_WINDOW) {
                chat.hide().map_err(|error| error.to_string())?;
            }
            Ok(())
        }
        MeetingWindowAction::Message => unreachable!(),
    }
}

/// Command channels the webview may reach. Mirrors the preload shim's
/// `invoke` map 1:1 — anything else is rejected before glue dispatch.
const ALLOWED_CHANNELS: &[&str] = &[
    "app-info",
    "desktop:host-info",
    "desktop:fs-op",
    "desktop:browse-path",
    "desktop:get-roots",
    "desktop:pick-directory",
    "desktop:open-external",
    "desktop:open-terminal-app",
    "desktop:search-op",
    "desktop:detect-providers",
    "desktop:provider-op",
    "desktop:tool-op",
    "desktop:terminal-op",
    "desktop:get-setting",
    "desktop:set-setting",
    "desktop:delete-setting",
    "credential:store",
    "credential:get",
    "credential:clear",
    "desktop:notify",
    "clipboard:read-text",
];

fn emit_glue_event(app: &AppHandle, channel: &str, payload: &Value) {
    match translate_glue_event(channel, payload) {
        Some((event, translated)) => {
            let _ = app.emit(&event, translated);
        }
        // translate_glue_event returns None only for native-only channels
        // (currently desktop:notify).
        None => notify_native(payload),
    }
}

fn notify_native(payload: &Value) {
    let title = payload
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Jait");
    let body = payload
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default();
    #[cfg(target_os = "linux")]
    {
        use std::process::Command;
        let _ = Command::new("notify-send").args([title, body]).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        use std::process::Command;
        let script = format!("display notification \"{}\" with title \"{}\"", body, title);
        let _ = Command::new("osascript").arg("-e").arg(script).spawn();
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (title, body);
    }
}

/// Install the glue → webview event pump. Glue worker threads (PTY readers,
/// provider runners, background shells) call this sink from arbitrary
/// threads; translations are pure and `Emitter::emit` is thread-safe.
pub fn install_sink(app: &AppHandle) -> HostSink {
    let handle = app.clone();
    Arc::new(move |channel, payload| emit_glue_event(&handle, channel, payload))
}

/// Set just before `app.exit(0)` so the window-close handler lets the main
/// window actually close instead of hiding (the legacy shell `isQuitting` parity).
static QUITTING: AtomicBool = AtomicBool::new(false);

/// Show + focus the main window. the legacy shell parity:
/// `mainWindow?.show(); mainWindow?.focus();` (tray click, second instance).
fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Tray icon, bundled with the Tauri application icons. Requires the
/// `image-png` tauri feature to decode at runtime.
fn tray_icon() -> tauri::Result<tauri::image::Image<'static>> {
    const TRAY_PNG: &[u8] = include_bytes!("../icons/32x32.png");
    tauri::image::Image::from_bytes(TRAY_PNG)
        .map_err(|e| tauri::Error::AssetNotFound(format!("tray-icon.png: {e}").into()))
}

/// Badge fill while PC resource sharing is on.
const TRAY_BADGE_SHARING: [u8; 3] = [14, 108, 168];
/// Badge fill while the first **Share with Jait** click is still installing
/// `JaitWorker` — shown immediately so the click visibly registers instead
/// of looking like nothing happened for the minutes setup takes.
const TRAY_BADGE_SETUP: [u8; 3] = [217, 119, 6];

/// Paint a sync badge over the bottom-right of an RGBA icon.
///
/// The badge spans half the icon width: Windows downscales the 32px tray
/// source to about 16px, so the previous 12px badge with 1px glyph strokes
/// shrank to an unreadable smudge. The glyph is two thick opposing arrows
/// (right on top, left below), which still reads as "sync" at tray size.
fn apply_tray_badge(rgba: &mut [u8], width: u32, height: u32, fill: [u8; 3]) {
    let (Ok(width), Ok(height)) = (usize::try_from(width), usize::try_from(height)) else {
        return;
    };
    if width == 0 || height == 0 || rgba.len() < width.saturating_mul(height).saturating_mul(4) {
        return;
    }
    let badge = (width / 2).max(1);
    let origin_x = width - badge;
    let origin_y = height - badge;
    let half = badge as f64 / 2.0;
    for y in 0..badge {
        for x in 0..badge {
            let dx = (x as f64 + 0.5 - half) / half;
            let dy = (y as f64 + 0.5 - half) / half;
            let radius = dx * dx + dy * dy;
            if radius > 1.0 {
                continue;
            }
            // Normalised badge coordinates: shafts are 3/16..5/16 and
            // 9/16..11/16 tall, heads are triangles at the ends.
            let (fx, fy) = (x as f64 / badge as f64, y as f64 / badge as f64);
            let in_glyph = (fy >= 5.0 / 16.0 && fy < 8.0 / 16.0 && fx < 13.0 / 16.0)
                || (fy >= 9.0 / 16.0 && fy < 12.0 / 16.0 && fx >= 3.0 / 16.0)
                || (fx >= 11.0 / 16.0 && (fy - 6.5 / 16.0).abs() <= (14.0 / 16.0 - fx) * 0.9)
                || (fx < 5.0 / 16.0 && (fy - 10.5 / 16.0).abs() <= (fx - 1.0 / 16.0) * 0.9);
            let color = if radius > 0.68 {
                [255, 255, 255, 255]
            } else if in_glyph {
                [255, 255, 255, 255]
            } else {
                [fill[0], fill[1], fill[2], 255]
            };
            let offset = ((origin_y + y) * width + origin_x + x) * 4;
            rgba[offset..offset + 4].copy_from_slice(&color);
        }
    }
}

/// Add a sync badge to the Windows worker tray icon.
#[cfg(windows)]
fn worker_tray_icon_with(fill: [u8; 3]) -> tauri::Result<tauri::image::Image<'static>> {
    let logo = tray_icon()?;
    let mut rgba = logo.rgba().to_vec();
    apply_tray_badge(&mut rgba, logo.width(), logo.height(), fill);
    Ok(tauri::image::Image::new_owned(rgba, logo.width(), logo.height()))
}

#[cfg(windows)]
fn worker_tray_icon() -> tauri::Result<tauri::image::Image<'static>> {
    worker_tray_icon_with(TRAY_BADGE_SHARING)
}

#[cfg(windows)]
fn setup_worker_tray_icon() -> tauri::Result<tauri::image::Image<'static>> {
    worker_tray_icon_with(TRAY_BADGE_SETUP)
}

/// Tray icon + background-runtime menu, mirroring `createTray` in
/// the legacy desktop shell: Show Jait / Screen Share submenu (Start/Stop Sharing →
/// `screenshare-start|stop` window events, the names the shim subscribes to) /
/// revoke remembered computer-control approval / Quit. Left-click shows the
/// window, right-click opens the menu (`tray.on("click")` + setContextMenu).
fn create_tray(app: &AppHandle, glue: &Arc<HostState>) -> tauri::Result<()> {
    fn revoke_computer_control(glue: &Arc<HostState>) {
        // Legacy shell: if (getSetting("computerControl.trustedUntil", 0) > now)
        // setSetting("computerControl.trustedUntil", 0); computerControl.stop().
        glue.revoke_computer_control();
        let trusted_until = glue
            .dispatch(
                "desktop:get-setting",
                &[json!("computerControl.trustedUntil")],
            )
            .ok()
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if trusted_until > 0 {
            let _ = glue.dispatch(
                "desktop:set-setting",
                &[json!("computerControl.trustedUntil"), json!(0)],
            );
        }
    }

    let show = MenuItemBuilder::with_id("tray-show", "Show Jait").build(app)?;
    let share_start = MenuItemBuilder::with_id("tray-share-start", "Start Sharing").build(app)?;
    let share_stop = MenuItemBuilder::with_id("tray-share-stop", "Stop Sharing").build(app)?;
    let share_submenu =
        Submenu::with_items(app, "Screen Share", true, &[&share_start, &share_stop])?;
    let revoke = MenuItemBuilder::with_id(
        "tray-revoke-computer-control",
        "Revoke computer control",
    )
    .build(app)?;
    let quit = MenuItemBuilder::with_id("tray-quit", "Quit").build(app)?;
    #[cfg(windows)]
    let worker_share = MenuItemBuilder::with_id("tray-worker-share", "Share with Jait").build(app)?;
    #[cfg(windows)]
    let worker_stop = MenuItemBuilder::with_id("tray-worker-stop", "Stop sharing this PC").enabled(false).build(app)?;
    let menu = MenuBuilder::new(app).item(&show);
    #[cfg(windows)]
    let menu = menu.separator().item(&worker_share).item(&worker_stop);
    let menu = menu
        .separator()
        .item(&share_submenu)
        .separator()
        .item(&revoke)
        .separator()
        .item(&quit)
        .build()?;

    let glue_for_menu = glue.clone();
    #[cfg(windows)]
    let active_worker_icon = worker_tray_icon()?;
    #[cfg(windows)]
    let setup_worker_icon = setup_worker_tray_icon()?;
    let icon = tray_icon()?;
    #[cfg(windows)]
    let idle_worker_icon = icon.clone();
    TrayIconBuilder::with_id("jait-tray")
        .icon(icon)
        .tooltip(if cfg!(windows) {
            "Jait Desktop · Resource sharing off"
        } else {
            "Jait Desktop"
        })
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "tray-show" => show_main_window(app),
            "tray-share-start" => {
                let _ = app.emit("screenshare-start", json!({}));
            }
            "tray-share-stop" => {
                let _ = app.emit("screenshare-stop", json!({}));
            }
            "tray-revoke-computer-control" => revoke_computer_control(&glue_for_menu),
            #[cfg(windows)]
            id @ ("tray-worker-share" | "tray-worker-stop") => {
                let worker = app.state::<ResourceWorker>();
                if id == "tray-worker-share" {
                    match worker.share() {
                        Ok(false) => {
                            let _ = worker_share.set_enabled(false);
                            let _ = worker_stop.set_enabled(true);
                            if let Some(tray) = app.tray_by_id("jait-tray") {
                                let _ =
                                    tray.set_tooltip(Some("Jait Desktop · Sharing PC resources"));
                                let _ = tray.set_icon(Some(active_worker_icon.clone()));
                            }
                            let _ = app
                                .emit("gateway:event", json!({"type": "resource.worker-changed"}));
                        }
                        Ok(true) => {
                            // First share: install + configure JaitWorker on a
                            // background thread so the tray stays responsive.
                            let _ = worker_share.set_enabled(false);
                            let _ = worker_stop.set_enabled(false);
                            if let Some(tray) = app.tray_by_id("jait-tray") {
                                let _ =
                                    tray.set_tooltip(Some("Jait Desktop · Setting up JaitWorker…"));
                                // Badge now, not after the multi-minute install:
                                // amber = setting up, blue (set by the thread
                                // on success) = sharing, none = off.
                                let _ = tray.set_icon(Some(setup_worker_icon.clone()));
                            }
                            let _ = app
                                .emit("gateway:event", json!({"type": "resource.worker-changed"}));
                            let worker_thread = (*worker).clone();
                            let app_thread = app.clone();
                            let share_item = worker_share.clone();
                            let stop_item = worker_stop.clone();
                            let active_icon = active_worker_icon.clone();
                            let idle_icon = idle_worker_icon.clone();
                            std::thread::spawn(move || {
                                let result = worker_thread.finish_setup();
                                let sharing = result.is_ok();
                                let _ = share_item.set_enabled(!sharing);
                                let _ = stop_item.set_enabled(sharing);
                                if let Some(tray) = app_thread.tray_by_id("jait-tray") {
                                    let label = match &result {
                                        Err(error) => {
                                            error.lines().next().unwrap_or(error.as_str())
                                        }
                                        Ok(()) => "Jait Desktop · Sharing PC resources",
                                    };
                                    let _ = tray.set_tooltip(Some(label));
                                    let icon = if sharing { &active_icon } else { &idle_icon };
                                    let _ = tray.set_icon(Some(icon.clone()));
                                }
                                if let Err(error) = &result {
                                    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
                                    app_thread
                                        .dialog()
                                        .message(error.as_str())
                                        .title("Jait PC resource sharing")
                                        .kind(MessageDialogKind::Warning)
                                        .show(|_| {});
                                }
                                let _ = app_thread.emit(
                                    "gateway:event",
                                    json!({"type": "resource.worker-changed"}),
                                );
                            });
                        }
                        Err(error) => {
                            let _ = worker_share.set_enabled(true);
                            let _ = worker_stop.set_enabled(worker.stop_failed());
                            if let Some(tray) = app.tray_by_id("jait-tray") {
                                let _ = tray.set_tooltip(Some(
                                    error.lines().next().unwrap_or(error.as_str()),
                                ));
                            }
                            use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
                            app.dialog()
                                .message(error.as_str())
                                .title("Jait PC resource sharing")
                                .kind(MessageDialogKind::Warning)
                                .show(|_| {});
                            let _ = app
                                .emit("gateway:event", json!({"type": "resource.worker-changed"}));
                        }
                    }
                } else {
                    let result = worker.stop();
                    let stopped = result.is_ok();
                    let _ = worker_share.set_enabled(stopped);
                    let _ = worker_stop.set_enabled(!stopped);
                    if let Some(tray) = app.tray_by_id("jait-tray") {
                        let label = match &result {
                            Err(error) => error.lines().next().unwrap_or(error.as_str()),
                            Ok(()) => "Jait Desktop · Resource sharing off",
                        };
                        let _ = tray.set_tooltip(Some(label));
                        let icon = if stopped {
                            &idle_worker_icon
                        } else {
                            &active_worker_icon
                        };
                        let _ = tray.set_icon(Some(icon.clone()));
                    }
                    if let Err(error) = &result {
                        use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
                        app.dialog()
                            .message(error.as_str())
                            .title("Jait PC resource sharing")
                            .kind(MessageDialogKind::Warning)
                            .show(|_| {});
                    }
                    let _ = app.emit("gateway:event", json!({"type": "resource.worker-changed"}));
                }
            }
            "tray-quit" => {
                QUITTING.store(true, Ordering::SeqCst);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            // Legacy shell: tray.on("click"/"double-click") → show + focus.
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

/// Single funnel for every legacy-style IPC call from the preload shim.
#[tauri::command]
pub async fn desktop_ipc(
    app: AppHandle,
    glue: State<'_, GlueHost>,
    channel: String,
    args: Vec<Value>,
) -> Result<Value, String> {
    match channel.as_str() {
        "desktop:notify" => {
            let payload = if args.first().is_some_and(Value::is_object) { args[0].clone() }
                else { json!({"title": args.first(), "body": args.get(1), "urgency": args.get(2)}) };
            #[cfg(windows)]
            {
                use tauri::Manager;
                let mut payload = payload;
                // Ignore any renderer-provided local path; only our cache may supply one.
                if let Some(object) = payload.as_object_mut() { object.remove("localIconUrl"); }
                let icon = payload.get("iconUrl").and_then(Value::as_str)
                    .and_then(|data| app.path().app_cache_dir().ok().and_then(|dir| crate::notification::cache_avatar(data, &dir.join("notification-avatars"))));
                if let Some(icon) = icon { payload["localIconUrl"] = json!(icon); }
                let window_app = app.clone();
                crate::notification::show(&app.config().identifier, &payload, move |event| {
                    let _ = window_app.emit("notification-dismissed", event);
                })?;
            }
            #[cfg(not(windows))]
            {
                use tauri_plugin_notification::NotificationExt;
                let mut builder = app.notification().builder()
                    .title(payload["title"].as_str().unwrap_or("Jait"))
                    .body(payload["body"].as_str().unwrap_or_default());
                // The Linux notification protocol accepts a local path as the icon.
                // macOS's notify-rust backend does not use this icon field.
                #[cfg(target_os = "linux")]
                if let Some(icon) = payload.get("iconUrl").and_then(Value::as_str)
                    .and_then(|data| app.path().app_cache_dir().ok().and_then(|dir| crate::notification::cache_avatar(data, &dir.join("notification-avatars"))))
                    .and_then(|uri| url::Url::parse(&uri).ok()?.to_file_path().ok())
                    .and_then(|path| path.to_str().map(str::to_owned))
                {
                    builder = builder.icon(icon);
                }
                builder.show().map_err(|e| e.to_string())?;
            }
            return Ok(json!({"ok": true}));
        }
        "desktop:close-notification" => {
            #[cfg(windows)]
            crate::notification::remove(
                &app.config().identifier,
                args.first().and_then(Value::as_str).unwrap_or_default(),
                args.get(1).and_then(Value::as_str),
            )?;
            return Ok(json!({"ok": true}));
        }
        "desktop:pending-notification" => return Ok(json!({"activation": app.state::<PendingNotification>().0.lock().clone()})),
        "desktop:acknowledge-notification" => {
            let state = app.state::<PendingNotification>();
            let mut pending = state.0.lock();
            if pending.as_ref().and_then(|v| v.get("id")) == args.first() { *pending = None; }
            return Ok(json!({"ok": true}));
        }
        _ => {}
    }
    #[cfg(windows)]
    if channel == "desktop:tool-op" && args.first().and_then(Value::as_str) == Some("resource.worker") {
        let empty = Value::Null;
        let input = args.get(1).unwrap_or(&empty);
        let owner = args.get(2).and_then(|meta| meta.get("sessionId")).and_then(Value::as_str);
        let background_id = args.get(2).and_then(|meta| meta.get("backgroundId")).and_then(Value::as_str).map(str::to_owned);
        let event_app = app.clone();
        return app.state::<ResourceWorker>().dispatch(input, owner, move |result| {
            if let Some(background_id) = background_id {
                let status = result["status"].as_str().unwrap_or("unknown");
                let output = result["outputTail"].as_str().unwrap_or_default();
                let _ = event_app.emit("gateway:event", json!({
                    "type": "tool.background-complete-from-child", "backgroundId": background_id,
                    "exitCode": result["exitCode"], "output": format!("PC worker {status}.\n{output}"),
                }));
            }
        });
    }
    if !ALLOWED_CHANNELS.contains(&channel.as_str()) {
        return Err(format!("unknown desktop channel: {channel}"));
    }
    let host = glue.0.clone();
    tauri::async_runtime::spawn_blocking(move || host.dispatch(&channel, &args))
        .await
        .map_err(|e| format!("desktop ipc join error: {e}"))?
}

/// Native directory picker for flows where the glue needs the OS shell.
/// Legacy shell parity: `dialog.showOpenDialog({ properties: ['openDirectory'] })`
/// resolved to a single path. Returns `None` when the user cancels; the shim
/// turns that into a canceled error for the renderer.
#[tauri::command]
pub async fn desktop_pick_directory_dialog(
    app: AppHandle,
    default_path: Option<String>,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, mut rx) = tauri::async_runtime::channel::<Result<Option<String>, String>>(1);
    let mut builder = app.dialog().file().set_title("Open project folder");
    if let Some(dir) = default_path {
        builder = builder.set_directory(dir);
    }
    builder.pick_folder(move |file| {
        let path = file
            .map(|f| f.into_path().map(|p| p.display().to_string()))
            .transpose()
            .map_err(|e| e.to_string());
        let _ = tx.blocking_send(path);
    });
    rx.recv()
        .await
        .unwrap_or_else(|| Err("dialog channel closed".into()))
}

#[tauri::command]
pub fn window_minimize(window: Window) -> Result<(), String> {
    window.minimize().map_err(|e| e.to_string())
}

/// tauri 2.x removed `Window::toggle_maximize`; replicate it manually.
/// Legacy shell parity: `win.isMaximized() ? win.unmaximize() : win.maximize()`.
///
/// Windows applies maximize/restore a beat after the call, so a rapid second
/// click can re-read the pre-toggle state and wedge the window in the
/// maximized mode (the "click twice and it sticks" bug). When the read says
/// "maximize", re-sample once after a short settle: if the first maximize
/// already landed meanwhile, this click restores instead of maximizing again.
/// A stale "maximized" read is harmless — a second restore is a no-op.
#[tauri::command]
pub fn window_toggle_maximize(window: Window) -> Result<(), String> {
    const SETTLE_MS: u64 = 50;
    let maxed = window.is_maximized().map_err(|e| e.to_string())?;
    if maxed {
        window.unmaximize().map_err(|e| e.to_string())
    } else {
        std::thread::sleep(std::time::Duration::from_millis(SETTLE_MS));
        let maxed_now = window.is_maximized().map_err(|e| e.to_string())?;
        if maxed_now {
            window.unmaximize().map_err(|e| e.to_string())
        } else {
            window.maximize().map_err(|e| e.to_string())
        }
    }
}

#[tauri::command]
pub fn window_close(window: Window) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn window_is_maximized(window: Window) -> Result<bool, String> {
    window.is_maximized().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn window_start_drag(window: Window) -> Result<(), String> {
    window.start_dragging().map_err(|e| e.to_string())
}

static PROJECT_WINDOW_SEQ: AtomicU64 = AtomicU64::new(0);

/// Detached "project" window — the legacy shell parity for
/// `jaitDesktop.openProjectWindow({ url, title })`.
#[tauri::command]
pub fn open_project_window(
    app: AppHandle,
    url: String,
    title: Option<String>,
) -> Result<Value, String> {
    let parsed: tauri::Url = url
        .parse()
        .map_err(|e| format!("open-project-window: invalid url {url:?}: {e}"))?;
    let n = PROJECT_WINDOW_SEQ.fetch_add(1, Ordering::Relaxed);
    let label = format!("project-{n}");
    let mut builder = WebviewWindowBuilder::new(&app, &label, WebviewUrl::External(parsed))
        .disable_drag_drop_handler();
    if let Some(t) = title {
        builder = builder.title(t);
    }
    builder
        .build()
        .map_err(|e| format!("open-project-window: {e}"))?;
    Ok(json!({ "label": label }))
}

/// Login-item state — the legacy shell parity for `desktop:get-login-item`
/// (the legacy desktop shell `app.getLoginItemSettings({ args: AUTO_START_ARGS })`).
/// The shim merges this with the persisted `launchAtLogin` setting.
#[tauri::command]
pub fn desktop_get_login_item(app: AppHandle) -> Result<Value, String> {
    use tauri_plugin_autostart::ManagerExt;
    let enabled = app
        .autolaunch()
        .is_enabled()
        .map_err(|e| format!("login-item: {e}"))?;
    Ok(json!({ "enabled": enabled, "supported": true }))
}

/// Login-item toggle — the legacy shell parity for `desktop:set-login-item`
/// (the legacy desktop shell `app.setLoginItemSettings({ openAtLogin, args })`).
/// The registered launcher keeps the `--hidden` arg from plugin init, so
/// login-time launches minimize to the tray exactly like the legacy shell.
#[tauri::command]
pub fn desktop_set_login_item(app: AppHandle, enabled: bool) -> Result<Value, String> {
    use tauri_plugin_autostart::ManagerExt;
    // auto-launch 0.5's Linux backend does a single-level `fs::create_dir` of
    // ~/.config/autostart, which fails with ENOENT when ~/.config itself is
    // missing (fresh profiles, containers). Create the full chain first —
    // the legacy desktop shell's app.setLoginItemSettings has no such quirk, so this keeps
    // `desktop:set-login-item` reliable everywhere.
    if enabled {
        let autostart_dir = dirs::config_dir()
            .ok_or_else(|| "login-item: no user config directory".to_string())?
            .join("autostart");
        std::fs::create_dir_all(&autostart_dir).map_err(|e| format!("login-item: {e}"))?;
    }
    let result = if enabled {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    result.map_err(|e| format!("login-item: {e}"))?;
    Ok(json!({ "ok": true, "enabled": enabled }))
}

/// Gateway URL — the legacy shell parity with the legacy desktop shell:
/// `process.env["JAIT_GATEWAY_URL"] ?? "http://localhost:8000"`.
fn gateway_url_from(env: Option<String>) -> String {
    env.unwrap_or_else(|| "http://localhost:8000".to_string())
}

fn gateway_url() -> String {
    gateway_url_from(std::env::var("JAIT_GATEWAY_URL").ok())
}

fn gateway_url_is_configured() -> bool {
    std::env::var("JAIT_GATEWAY_URL").is_ok()
}

/// Renderer URL. the legacy shell dev loads `http://localhost:3000` (vite dev server,
/// overridable via `JAIT_WEB_DEV_URL`); packaged builds load the bundled web
/// app from extraResources. Tauri parity:
/// 1. `JAIT_WEB_DEV_URL` — explicit dev server URL, always wins,
/// 2. `frontend` feature — the built web dist configured by
///    `frontendDist` is compiled into the binary and served from
///    tauri://localhost,
/// 3. fallback — gateway serves the same web bundle (packages/gateway serves
///    apps/web/dist in production), so load it from the gateway URL.
fn web_url(gateway: &str) -> WebviewUrl {
    if let Ok(dev) = std::env::var("JAIT_WEB_DEV_URL") {
        if let Ok(parsed) = dev.parse() {
            return WebviewUrl::External(parsed);
        }
    }
    #[cfg(feature = "frontend")]
    return WebviewUrl::App("index.html".into());
    #[cfg(not(feature = "frontend"))]
    {
        let url = format!("{gateway}/");
        if let Ok(parsed) = url.parse() {
            return WebviewUrl::External(parsed);
        }
        WebviewUrl::App("index.html".into())
    }
}

/// Boot constants injected as an initialization script *before* the shim,
/// mirroring the legacy desktop shell / the preload shim contract (gatewayUrl, deviceID).
fn boot_script(
    gateway: &str,
    gateway_configured: bool,
    version: &str,
    glue: &Arc<HostState>,
    open_folder: Option<&std::path::Path>,
) -> String {
    let device_id = glue
        .dispatch("desktop:host-info", &[json!("device-id")])
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    // `openFolder` feeds the shim's initial onOpenFolder callback (the legacy shell:
    // mainWindow.webContents.send("renderer:open-folder", folder) after
    // did-finish-load when launched with --open-folder / a file argument).
    let open_folder_json = match open_folder {
        Some(path) => {
            serde_json::to_string(&path.display().to_string()).unwrap_or_else(|_| "null".into())
        }
        None => "null".to_string(),
    };
    format!(
        "window.__JAIT_DESKTOP_BOOT__ = {{ gatewayUrl: {}, gatewayConfigured: {}, version: {}, deviceID: {}, openFolder: {}, platform: {}, runtime: 'tauri' }};",
        serde_json::to_string(gateway).unwrap_or_else(|_| "null".into()),
        gateway_configured,
        serde_json::to_string(version).unwrap_or_else(|_| "null".into()),
        serde_json::to_string(&device_id).unwrap_or_else(|_| "null".into()),
        open_folder_json,
        serde_json::to_string(jait_desktop_core::info::platform_name())
            .unwrap_or_else(|_| "null".into()),
    )
}

/// The preload shim, compiled into the binary at build-time via include_str!.
const SHIM_JS: &str = include_str!("../guest-js/shim.js");

/// Linux window managers already provide reliable dragging, caption controls,
/// resizing, and desktop integration. Keep their native frame instead of
/// depending on WebKitGTK's handling of a synthetic HTML drag region.
fn use_native_window_decorations() -> bool {
    cfg!(target_os = "linux")
}

pub fn run() {
    // Launch flags shared with the legacy shell: --hidden (start minimized to the
    // tray) and --open-folder / bare absolute path (pre-load a folder).
    let opts = crate::launch_options_from_argv(&std::env::args().collect::<Vec<String>>());
    let glue = Arc::new(HostState::new());
    tauri::Builder::default()
        // Legacy shell `requestSingleInstanceLock` parity. Must be registered
        // first (plugin docs) so a second launch is rejected before any
        // window work happens.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            // Legacy shell second-instance handler: focus the main window and
            // forward any `--open-folder` / bare path hand-off to the
            // renderer (the legacy desktop shell sends `renderer:open-folder`).
            show_main_window(app);
            if receive_notification_args(app, &argv) { return; }
            if let Some(folder) = crate::resolve_folder_arg(&argv) {
                let _ = app.emit(
                    "open-folder",
                    json!({ "folderPath": folder.display().to_string() }),
                );
            }
        }))
        // Login-item (launch at login) parity for the legacy desktop shell's
        // `desktop:get/set-login-item`. The `--hidden` args match the legacy desktop shell's
        // AUTO_START_ARGS so a login-time launch minimizes to the tray.
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        // Plugins the shim/preload can reach through `plugin:*` invokes. The
        // capability file grants them, but nothing works unless they are
        // actually registered on this builder.
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_deep_link::init())
        .manage(PendingNotification::default())
        // desktop-shell parity auto-updater (tauri-plugin-updater + custom
        // check/download/install commands in super::updater). Config lives in
        // tauri.conf.json `plugins.updater`.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(GlueHost(glue.clone()))
        .setup(move |app| {
            glue.add_sink(install_sink(app.handle()));
            receive_notification_args(app.handle(), &std::env::args().collect::<Vec<_>>());

            // First-launch login-item takeover: re-adopt the OS autostart
            // choice made for the legacy desktop shell install (shared Run key on
            // Windows, ~/.config/autostart on Linux) before the window
            // builds, whatever the launch origin (hand, old autostart
            // entry, or the OS at boot).
            login_item::sync_login_item(app.handle(), &glue);

            let host = Arc::new(Mutex::new(GatewayHost::new(
                app.path().resource_dir()?.join("gateway"),
                app.path().app_data_dir()?.join("gateway-host"),
            )));
            let config = host.lock().config.clone();
            let gateway = config.url().unwrap_or_else(gateway_url);
            let gateway_configured = config.url().is_some() || gateway_url_is_configured();
            app.manage(DesktopGateway(host.clone()));
            #[cfg(windows)]
            app.manage(ResourceWorker::default());
            let weak = Arc::downgrade(&host);
            std::thread::spawn(move || {
                if let Some(host) = weak.upgrade() {
                    let _ = host.lock().start();
                }
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    let Some(host) = weak.upgrade() else {
                        break;
                    };
                    host.lock().monitor();
                }
            });
            let version = app.package_info().version.to_string();
            let mut boot = boot_script(
                &gateway,
                gateway_configured,
                &version,
                &glue,
                opts.open_folder.as_deref(),
            );

            boot.push_str(&format!(
                "window.__JAIT_DESKTOP_BOOT__.gatewayConfig = {};",
                serde_json::to_string(&config)?
            ));

            let mut builder = WebviewWindowBuilder::new(app, "main", web_url(&gateway))
                .title("Jait")
                .inner_size(1440.0, 900.0)
                .min_inner_size(960.0, 640.0)
                .decorations(use_native_window_decorations());
            // --hidden launch: build the window hidden; the tray Show item /
            // second-instance callback bring it up later.
            if opts.start_hidden {
                builder = builder.visible(false);
            }
            // The web app handles project and chat drops with HTML drag events.
            let builder = builder.disable_drag_drop_handler();
            builder
                // init scripts run in order before any page script — same
                // guarantee as the legacy desktop shell's preload on every navigation.
                .initialization_script(&boot)
                .initialization_script(SHIM_JS)
                .build()?;
            // Legacy shell parity: tray icon + background menu (createTray).
            create_tray(app.handle(), &glue)?;
            updater::spawn_poll(app.handle().clone());
            Ok(())
        })
        // Closing the main window hides it instead of exiting so tray
        // background behavior keeps webview state alive (the legacy shell
        // `close` → preventDefault + hide unless isQuitting).
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" && !QUITTING.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            // Keep a visible meeting chat attached to the recorder's right edge while it moves.
            if window.label() == MEETING_WINDOW && matches!(event, tauri::WindowEvent::Moved(_)) {
                let app = window.app_handle();
                if app
                    .get_webview_window(MEETING_CHAT_WINDOW)
                    .is_some_and(|chat| chat.is_visible().unwrap_or(false))
                {
                    let _ = attach_meeting_chat(app);
                }
            }
        })
        .manage(crate::meeting_audio::MeetingPlayback::default())
        .invoke_handler(tauri::generate_handler![
            desktop_meeting_playback,
            desktop_open_meeting_note,
            desktop_meeting_window,
            desktop_ipc,
            desktop_gateway_status,
            desktop_gateway_configure,
            desktop_gateway_restart_app,
            desktop_pick_directory_dialog,
            window_minimize,
            window_toggle_maximize,
            window_close,
            window_is_maximized,
            window_start_drag,
            open_project_window,
            desktop_get_login_item,
            desktop_set_login_item,
            desktop_update_check,
            desktop_update_download,
            desktop_update_install,
        ])
        .build(tauri::generate_context!())
        .expect("error while building jait desktop shell")
        .run(|app_handle, event| {
            // Glue children (PTY shells, background commands) rely on process
            // teardown at exit; HostState has no stop_all() yet — tracked in
            // the legacy desktop shell-parity gap report.
            if let RunEvent::Exit = event {
                #[cfg(windows)]
                if let Some(worker) = app_handle.try_state::<ResourceWorker>() {
                    let _ = worker.stop();
                }
                if let Some(host) = app_handle.try_state::<DesktopGateway>() {
                    host.0.lock().stop();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_url_defaults_to_localhost() {
        // Legacy shell: process.env["JAIT_GATEWAY_URL"] ?? "http://localhost:8000"
        assert_eq!(gateway_url_from(None), "http://localhost:8000");
        assert_eq!(
            gateway_url_from(Some("http://192.168.1.10:8000".into())),
            "http://192.168.1.10:8000"
        );
    }

    #[test]
    fn linux_uses_native_window_decorations() {
        assert_eq!(use_native_window_decorations(), cfg!(target_os = "linux"));
    }

    fn pixel(rgba: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
        let offset = (y * width + x) * 4;
        rgba[offset..offset + 4].try_into().unwrap()
    }

    #[test]
    fn tray_badge_covers_bottom_right_and_leaves_rest_alone() {
        // 32x32 source is downscaled to ~16px in the Windows tray, so the
        // badge must span half the icon and stay recognisable there.
        let mut rgba = vec![0u8; 32 * 32 * 4];
        apply_tray_badge(&mut rgba, 32, 32, TRAY_BADGE_SHARING);
        assert_eq!(pixel(&rgba, 32, 24, 24), [14, 108, 168, 255]); // badge centre
        assert_eq!(pixel(&rgba, 32, 23, 22), [255, 255, 255, 255]); // sync glyph shaft
        assert_eq!(pixel(&rgba, 32, 24, 16), [255, 255, 255, 255]); // white ring
        assert_eq!(pixel(&rgba, 32, 0, 0), [0, 0, 0, 0]); // logo untouched
        assert_eq!(pixel(&rgba, 32, 16, 16), [0, 0, 0, 0]); // outside the circle
    }

    #[test]
    fn tray_badge_scales_to_the_bundled_1024px_icon() {
        // `icons/32x32.png` is really 1024x1024; the old fixed 12px badge
        // became a sub-pixel speck after Windows downscaled it for the tray.
        let mut rgba = vec![0u8; 1024 * 1024 * 4];
        apply_tray_badge(&mut rgba, 1024, 1024, TRAY_BADGE_SHARING);
        assert_eq!(pixel(&rgba, 1024, 768, 768), [14, 108, 168, 255]);
        assert_eq!(pixel(&rgba, 1024, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn tray_badge_setup_fill_differs_from_sharing_fill() {
        assert_ne!(TRAY_BADGE_SETUP, TRAY_BADGE_SHARING);
        let mut rgba = vec![0u8; 32 * 32 * 4];
        apply_tray_badge(&mut rgba, 32, 32, TRAY_BADGE_SETUP);
        assert_eq!(pixel(&rgba, 32, 24, 24), [TRAY_BADGE_SETUP[0], TRAY_BADGE_SETUP[1], TRAY_BADGE_SETUP[2], 255]);
    }

    #[test]
    fn tray_badge_tolerates_tiny_and_short_buffers() {
        let mut tiny = vec![0u8; 8 * 8 * 4];
        apply_tray_badge(&mut tiny, 8, 8, TRAY_BADGE_SHARING);
        let mut short = vec![0u8; 4];
        apply_tray_badge(&mut short, 32, 32, TRAY_BADGE_SHARING);
        apply_tray_badge(&mut short, 0, 0, TRAY_BADGE_SHARING);
    }
}
