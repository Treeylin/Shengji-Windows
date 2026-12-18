use shengji_domain::{codes, Fault, HotAction, Route};
use shengji_engine::service::{Engine, UiHooks};
use shengji_platform::global_hotkeys::GlobalHotkeys;
use shengji_platform::system;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_notification::{ActionPerformed, NotificationExt};

/// The only title/body pairs a background job notification may show. The native
/// toast boundary refuses anything else so transcript text, file paths or
/// secrets can never leak into a Windows notification by accident.
const JOB_NOTIFY_COPY: &[(&str, &str)] = &[
    ("会后整理完成", "逐字稿和纪要已生成。"),
    ("会后整理失败", "可在会议里点「继续」。"),
    ("已取消转写", "录音和笔记已保留。"),
];

fn is_job_notify_copy(title: &str, body: &str) -> bool {
    JOB_NOTIFY_COPY.iter().any(|(t, b)| *t == title && *b == body)
}

fn redact_copy(text: &str) -> String {
    if JOB_NOTIFY_COPY.iter().any(|(t, b)| *t == text || *b == text) {
        text.to_string()
    } else {
        format!("<redacted chars={}>", text.chars().count())
    }
}

/// Appends one non-sensitive line to `<data root>/Logs/notify.log` and stderr.
/// `event` must never contain transcript text, secrets or user file paths.
pub fn log_notify_event(engine: &Engine, event: &str) {
    let dir = engine.root().join("Logs");
    let line = format!(
        "{} {}",
        chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%.3f%:z"),
        event
    );
    if std::fs::create_dir_all(&dir).is_ok() {
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("notify.log"))
        {
            let _ = writeln!(file, "{line}");
        }
    }
    eprintln!("[notify] {line}");
}

/// The click payload carries only the opaque meeting id in `extra`; the title
/// and body are fixed spec copy and are never used for routing.
pub fn notification_meeting_id(performed: &ActionPerformed) -> Option<String> {
    performed
        .notification()
        .and_then(|n| n.extra().get("meetingId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// A notification click opens the notified meeting in the main window.
pub fn notification_route(meeting_id: &str) -> Route {
    Route {
        name: "transcript".into(),
        meeting_id: Some(meeting_id.to_string()),
        tab: None,
    }
}

/// Handles a click/action reported by the notification plugin. Runs on the
/// plugin's background thread, never on the window event loop.
pub fn handle_notification_action(hooks: &AppHooks, performed: &ActionPerformed) {
    let action = performed.action_id();
    let Some(meeting_id) = notification_meeting_id(performed) else {
        log_notify_event(
            &hooks.engine,
            &format!("action=ignored actionId={action} reason=missing_meeting_id"),
        );
        return;
    };
    if action != "tap" && action != "default" {
        log_notify_event(
            &hooks.engine,
            &format!("action=ignored actionId={action} reason=unsupported_action meetingId={meeting_id}"),
        );
        return;
    }
    match hooks.open_route(&notification_route(&meeting_id)) {
        Ok(()) => log_notify_event(
            &hooks.engine,
            &format!("action=open_meeting actionId={action} meetingId={meeting_id} route=transcript"),
        ),
        Err(fault) => log_notify_event(
            &hooks.engine,
            &format!(
                "action=open_meeting_failed actionId={action} meetingId={meeting_id} error={}",
                fault.message
            ),
        ),
    }
}

pub struct AppHooks {
    pub app: AppHandle,
    pub engine: Arc<Engine>,
    pub hotkeys: Arc<GlobalHotkeys>,
    pub hud_positioned: Mutex<bool>,
    pub flash_generation: Mutex<u64>,
}

impl AppHooks {
    pub fn new(app: AppHandle, engine: Arc<Engine>, hotkeys: Arc<GlobalHotkeys>) -> Self {
        Self {
            app,
            engine,
            hotkeys,
            hud_positioned: Mutex::new(false),
            flash_generation: Mutex::new(0),
        }
    }

    fn hwnd_of(&self, label: &str) -> Option<isize> {
        let window = self.app.get_webview_window(label)?;
        window.hwnd().ok().map(|h| h.0 as isize)
    }

    fn show_main(&self) {
        if let Some(window) = self.app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }

    fn ensure_hud_window(&self) -> Result<(), Fault> {
        if self.app.get_webview_window("hud").is_some() {
            return Ok(());
        }
        let hud = WebviewWindowBuilder::new(
            &self.app,
            "hud",
            WebviewUrl::App("index.html?win=hud".into()),
        )
        .title("声迹悬浮条")
        .inner_size(360.0, 84.0)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .visible(false)
        .focused(false)
        .build()
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法创建悬浮条窗口：{e}")))?;
        if let Ok(hwnd) = hud.hwnd() {
            system::set_window_no_activate(hwnd.0 as isize, true);
            system::exclude_window_from_capture(hwnd.0 as isize);
        }
        *self.hud_positioned.lock().unwrap() = false;
        Ok(())
    }

    fn ensure_aux_window(&self, label: &str, tab: &str) -> Result<(), Fault> {
        if let Some(window) = self.app.get_webview_window(label) {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        } else {
            let (title, query, width, height) = match label {
                "preferences" => ("声迹设置", "preferences", 684.0, 618.0),
                "library" => ("声迹资料库", "library", 620.0, 520.0),
                _ => return Err(Fault::new(codes::INVALID_REQUEST, "未知窗口。")),
            };
            let url = format!("index.html?win={query}&tab={tab}");
            let window = WebviewWindowBuilder::new(
                &self.app,
                label,
                WebviewUrl::App(url.into()),
            )
            .title(title)
            .inner_size(width, height)
            .resizable(false)
            .center()
            .build()
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法打开窗口：{e}")))?;
            let _ = window.show();
            let _ = window.set_focus();
        }
        let route = Route {
            name: if label == "preferences" { "settings".into() } else { "library".into() },
            meeting_id: None,
            tab: Some(tab.to_string()),
        };
        let _ = self.engine.emit_event(
            "app.route",
            None,
            None,
            None,
            None,
            serde_json::json!({"route": route}),
        );
        Ok(())
    }

    fn position_hud_default(&self) {
        let Some(window) = self.app.get_webview_window("hud") else { return };
        let Some(display) = system::displays().into_iter().find(|d| d.primary) else { return };
        let size = window.outer_size().unwrap_or_else(|_| PhysicalSize::new(360, 84));
        let margin = (12.0 * display.scale) as i32;
        let x = display.work_x + display.work_width - size.width as i32 - margin;
        // Default to the top-right corner (spec): expanding then grows downward.
        let y = display.work_y + margin;
        let _ = window.set_position(PhysicalPosition::new(x, y));
        *self.hud_positioned.lock().unwrap() = true;
    }

    /// Sends the Windows toast for a background job event. The existing
    /// in-app `app.notify` event stays untouched; QA builds (including every
    /// `--test-library` run) only log and never show a system notification.
    fn send_native_notification(&self, meeting_id: &str, title: &str, body: &str) {
        let meeting_id = meeting_id.trim();
        let title_log = redact_copy(title);
        let body_log = redact_copy(body);
        if self.engine.cfg.qa {
            log_notify_event(
                &self.engine,
                &format!("native=skipped reason=qa_build meetingId={meeting_id} title={title_log:?}"),
            );
            return;
        }
        if !is_job_notify_copy(title, body) {
            log_notify_event(
                &self.engine,
                &format!(
                    "native=skipped reason=non_spec_copy meetingId={meeting_id} title={title_log:?} body={body_log:?}"
                ),
            );
            return;
        }
        // Only the spec title/body and the opaque meeting id (in `extra`) are
        // handed to Windows; no transcript text, paths or secrets are included.
        let result = self
            .app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .extra("meetingId", meeting_id)
            .show();
        match result {
            Ok(()) => log_notify_event(
                &self.engine,
                &format!(
                    "native=submitted meetingId={meeting_id} title={title_log:?} body={body_log:?} extra=meetingId"
                ),
            ),
            Err(error) => log_notify_event(
                &self.engine,
                &format!("native=error meetingId={meeting_id} title={title_log:?} error={error}"),
            ),
        }
    }
}

impl UiHooks for AppHooks {
    fn open_route(&self, route: &Route) -> Result<(), Fault> {
        match route.name.as_str() {
            "settings" => {
                let tab = route.tab.clone().unwrap_or_else(|| "general".into());
                self.ensure_aux_window("preferences", &tab)
            }
            "library" => {
                let tab = route.tab.clone().unwrap_or_else(|| "voiceprints".into());
                self.ensure_aux_window("library", &tab)
            }
            _ => {
                self.show_main();
                let _ = self.engine.emit_event(
                    "app.route",
                    route.meeting_id.as_deref(),
                    None,
                    None,
                    None,
                    serde_json::json!({"route": route}),
                );
                Ok(())
            }
        }
    }

    fn hud_show(&self, show: bool) -> Result<(), Fault> {
        if show {
            self.ensure_hud_window()?;
        }
        let Some(window) = self.app.get_webview_window("hud") else {
            return Err(Fault::new(codes::APP_REQUIRED, "悬浮条窗口未就绪。"));
        };
        if show {
            if !*self.hud_positioned.lock().unwrap() {
                self.position_hud_default();
            }
            if let Ok(hwnd) = window.hwnd() {
                system::set_window_no_activate(hwnd.0 as isize, true);
                system::show_window_no_activate(hwnd.0 as isize);
            } else {
                let _ = window.show();
            }
            let _ = self.engine.emit_event(
                "hud.state",
                None,
                None,
                None,
                None,
                serde_json::json!({"visible": true}),
            );
        } else {
            let _ = window.hide();
            // Spec: the HUD is destroyed after a successful stop, so it can
            // never linger on screen (it is recreated on the next recording).
            let _ = window.destroy();
            *self.hud_positioned.lock().unwrap() = false;
        }
        Ok(())
    }

    fn hud_move(&self, display_id: &str, x_dip: f64, y_dip: f64) -> Result<(), Fault> {
        let Some(window) = self.app.get_webview_window("hud") else {
            return Err(Fault::new(codes::APP_REQUIRED, "悬浮条窗口未就绪。"));
        };
        // Dragging is performed by the webview itself (startDragging); the
        // frontend's post-drag callback carries no display id and needs no
        // second move.
        if display_id.is_empty() {
            return Ok(());
        }
        let display = system::displays()
            .into_iter()
            .find(|d| d.id == display_id)
            .ok_or_else(|| Fault::new(codes::SOURCE_UNAVAILABLE, "找不到鼠标所在显示器。"))?;
        let size = window.outer_size().unwrap_or_else(|_| PhysicalSize::new(360, 84));
        let x = display.x + (x_dip * display.scale).round() as i32;
        let y = display.y + (y_dip * display.scale).round() as i32;
        let x = x.clamp(display.work_x, (display.work_x + display.work_width - size.width as i32).max(display.work_x));
        let y = y.clamp(display.work_y, (display.work_y + display.work_height - size.height as i32).max(display.work_y));
        window
            .set_position(PhysicalPosition::new(x, y))
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法移动悬浮条：{e}")))?;
        *self.hud_positioned.lock().unwrap() = true;
        Ok(())
    }

    fn hud_expand(&self, expanded: bool, focus_note: bool) -> Result<(), Fault> {
        let Some(window) = self.app.get_webview_window("hud") else {
            return Err(Fault::new(codes::APP_REQUIRED, "悬浮条窗口未就绪。"));
        };
        let old_pos = window.outer_position().ok();
        let scale = window.scale_factor().unwrap_or(1.0);
        let target_logical_h = if expanded { 480.0 } else { 84.0 };
        let _ = window.set_size(tauri::Size::Logical(tauri::LogicalSize::new(360.0, target_logical_h)));
        if let Some(pos) = old_pos {
            let target_h = (target_logical_h * scale).round() as i32;
            // Keep the top edge fixed and grow downward. If the window was
            // dragged close to the bottom, clamp so the panel stays on screen.
            let mut new_y = pos.y;
            if let Some(display) = system::displays().into_iter().find(|d| {
                pos.x >= d.x && pos.x < d.x + d.width && pos.y >= d.y && pos.y < d.y + d.height
            }) {
                let max_y = (display.work_y + display.work_height - target_h).max(display.work_y);
                new_y = new_y.clamp(display.work_y, max_y);
            }
            let _ = window.set_position(PhysicalPosition::new(pos.x, new_y));
        }
        if let Ok(hwnd) = window.hwnd() {
            if focus_note {
                system::set_window_no_activate(hwnd.0 as isize, false);
                let _ = window.set_focus();
            } else {
                system::set_window_no_activate(hwnd.0 as isize, true);
            }
        }
        let _ = self.engine.emit_event(
            "hud.state",
            None,
            None,
            None,
            None,
            serde_json::json!({"expanded": expanded, "focusNote": focus_note}),
        );
        Ok(())
    }

    fn shutter_flash(&self, display_id: &str) -> Result<(), Fault> {
        let Some(window) = self.app.get_webview_window("shutter") else {
            return Ok(());
        };
        let Some(display) = system::displays().into_iter().find(|d| d.id == display_id) else {
            return Ok(());
        };
        let _ = window.set_position(PhysicalPosition::new(display.x, display.y));
        let _ = window.set_size(PhysicalSize::new(display.width as u32, display.height as u32));
        let generation = {
            let mut g = self.flash_generation.lock().unwrap();
            *g += 1;
            *g
        };
        if let Ok(hwnd) = window.hwnd() {
            system::set_window_no_activate(hwnd.0 as isize, true);
            system::show_window_no_activate(hwnd.0 as isize);
        }
        let app = self.app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(430));
            let _ = app.emit("shutter-hide", generation);
            if let Some(w) = app.get_webview_window("shutter") {
                let _ = w.hide();
            }
        });
        Ok(())
    }

    fn tray_state(&self, recording: bool) -> Result<(), Fault> {
        crate::tray::update_menu(&self.app, recording)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法更新托盘菜单：{e}")))
    }

    fn quit(&self) -> Result<(), Fault> {
        self.app.exit(0);
        Ok(())
    }

    fn notify(&self, meeting_id: &str, title: &str, body: &str) -> Result<(), Fault> {
        let _ = self.engine.emit_event(
            "app.notify",
            Some(meeting_id),
            None,
            None,
            None,
            serde_json::json!({"title": title, "body": body, "meetingId": meeting_id}),
        );
        self.send_native_notification(meeting_id, title, body);
        Ok(())
    }

    fn try_hotkey(&self, action: &str, combo: &str) -> Result<(), Fault> {
        let action = HotAction::parse(action)
            .ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "未知的快捷键动作。"))?;
        self.hotkeys.set(action, combo)
    }
}

pub fn handle_hotkey(engine: &Arc<Engine>, action: HotAction) {
    if let Some(session) = engine.session_snapshot() {
        match action {
            HotAction::Record => {
                if session.phase == "recording" {
                    let _ = engine.record_stop(&session.id);
                }
            }
            HotAction::Capture => {
                if let Ok(anchor) = engine.record_anchor(&session.id) {
                    if let Ok(cursor) = system::cursor_info() {
                        let _ = engine.timeline_capture(&session.id, &anchor, &cursor.display_id);
                    }
                }
            }
            HotAction::Note => {
                let _ = engine.run_hook(|h| {
                    h.hud_show(true)?;
                    h.hud_expand(true, true)
                });
            }
            HotAction::Mark => {
                if let Ok(anchor) = engine.record_anchor(&session.id) {
                    let _ = engine.timeline_mark(&session.id, &anchor);
                }
            }
        }
    } else if action == HotAction::Record {
        let _ = engine.record_start(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action_performed(value: serde_json::Value) -> ActionPerformed {
        serde_json::from_value(value).expect("notification action payload")
    }

    #[test]
    fn tap_payload_routes_to_the_notified_meeting() {
        let performed = action_performed(serde_json::json!({
            "actionId": "tap",
            "inputValue": null,
            "notification": {
                "id": 42,
                "title": "会后整理失败",
                "body": "可在会议里点「继续」。",
                "extra": { "meetingId": "meeting-123" }
            }
        }));
        assert_eq!(notification_meeting_id(&performed).as_deref(), Some("meeting-123"));
        let route = notification_route("meeting-123");
        assert_eq!(route.name, "transcript");
        assert_eq!(route.meeting_id.as_deref(), Some("meeting-123"));
        assert_eq!(route.tab, None);
    }

    #[test]
    fn payload_without_meeting_id_is_ignored() {
        let performed = action_performed(serde_json::json!({
            "actionId": "tap",
            "inputValue": null,
            "notification": { "id": 1, "extra": {} }
        }));
        assert_eq!(notification_meeting_id(&performed), None);
    }

    #[test]
    fn blank_meeting_id_is_ignored() {
        let performed = action_performed(serde_json::json!({
            "actionId": "tap",
            "inputValue": null,
            "notification": { "id": 1, "extra": { "meetingId": "  " } }
        }));
        assert_eq!(notification_meeting_id(&performed), None);
    }

    #[test]
    fn only_spec_job_copy_reaches_the_native_toast() {
        assert!(is_job_notify_copy("会后整理完成", "逐字稿和纪要已生成。"));
        assert!(is_job_notify_copy("会后整理失败", "可在会议里点「继续」。"));
        assert!(is_job_notify_copy("已取消转写", "录音和笔记已保留。"));
        assert!(!is_job_notify_copy("会后整理失败", "C:\\Users\\me\\secret.txt"));
        assert_eq!(redact_copy("会后整理失败"), "会后整理失败");
        assert!(redact_copy("C:\\Users\\me\\secret.txt").contains("redacted"));
        assert!(redact_copy("逐字稿正文").contains("redacted"));
    }
}
