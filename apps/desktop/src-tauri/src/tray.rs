use shengji_domain::Track;
use shengji_engine::service::Engine;
use shengji_platform::system;
use std::sync::Arc;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager};

fn build_menu(app: &AppHandle, recording: bool) -> tauri::Result<Menu<tauri::Wry>> {
    if recording {
        let end = MenuItemBuilder::with_id("tray-end", "结束并保存").build(app)?;
        let mark = MenuItemBuilder::with_id("tray-mark", "标记重点").build(app)?;
        let note = MenuItemBuilder::with_id("tray-note", "记一笔").build(app)?;
        let capture = MenuItemBuilder::with_id("tray-capture", "截图").build(app)?;
        let reconnect = MenuItemBuilder::with_id("tray-reconnect", "重连会议声音").build(app)?;
        let open = MenuItemBuilder::with_id("tray-open", "打开会议窗口").build(app)?;
        let quit = MenuItemBuilder::with_id("tray-quit", "退出声迹").build(app)?;
        MenuBuilder::new(app)
            .item(&end)
            .item(&mark)
            .item(&note)
            .item(&capture)
            .item(&reconnect)
            .separator()
            .item(&open)
            .item(&quit)
            .build()
    } else {
        let start = MenuItemBuilder::with_id("tray-start", "开始录音").build(app)?;
        let open = MenuItemBuilder::with_id("tray-open", "打开会议窗口").build(app)?;
        let quit = MenuItemBuilder::with_id("tray-quit", "退出声迹").build(app)?;
        MenuBuilder::new(app)
            .item(&start)
            .separator()
            .item(&open)
            .item(&quit)
            .build()
    }
}

pub fn setup(app: &AppHandle, engine: Arc<Engine>) -> tauri::Result<()> {
    let menu = build_menu(app, false)?;
    let mut builder = TrayIconBuilder::with_id("main")
        .menu(&menu)
        .tooltip("声迹")
        .show_menu_on_left_click(true)
        .on_menu_event(move |app, event| {
            let id = event.id().as_ref().to_string();
            handle_menu(app, &engine, &id);
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

pub fn update_menu(app: &AppHandle, recording: bool) -> tauri::Result<()> {
    if let Some(tray) = app.tray_by_id("main") {
        let menu = build_menu(app, recording)?;
        tray.set_menu(Some(menu))?;
    }
    Ok(())
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn handle_menu(app: &AppHandle, engine: &Arc<Engine>, id: &str) {
    // Tray callbacks run on the UI thread. Recording, playback, hashing and
    // native dialogs can block, so run them off the UI thread.
    if id != "tray-open" {
        let app = app.clone();
        let engine = engine.clone();
        let id = id.to_string();
        let _ = std::thread::Builder::new()
            .name("sj-tray-action".into())
            .spawn(move || run_menu_action(&app, &engine, &id));
        return;
    }
    match id {
        "tray-open" => show_main(app),
        _ => {}
    }
}

fn run_menu_action(app: &AppHandle, engine: &Arc<Engine>, id: &str) {
    match id {
        "tray-start" => {
            if let Err(fault) = engine.record_start(None) {
                show_main(app);
                let _ = engine.emit_event(
                    "app.notify",
                    None,
                    None,
                    None,
                    None,
                    serde_json::json!({"title": "无法开始录音", "body": fault.message}),
                );
            }
        }
        "tray-end" => {
            if let Some(session) = engine.session_snapshot() {
                if let Err(fault) = engine.record_stop(&session.id) {
                    show_main(app);
                    let _ = engine.emit_event(
                        "app.notify",
                        Some(&session.meeting_id),
                        None,
                        None,
                        None,
                        serde_json::json!({"title": "保存录音失败", "body": fault.message}),
                    );
                }
            }
        }
        "tray-capture" => {
            if let Some(session) = engine.session_snapshot() {
                if let Ok(anchor) = engine.record_anchor(&session.id) {
                    if let Ok(cursor) = system::cursor_info() {
                        let _ = engine.timeline_capture(&session.id, &anchor, &cursor.display_id);
                    }
                }
            }
        }
        "tray-note" => {
            if engine.session_snapshot().is_some() {
                let _ = engine.run_hook(|h| {
                    h.hud_show(true)?;
                    h.hud_expand(true, true)
                });
            }
        }
        "tray-mark" => {
            if let Some(session) = engine.session_snapshot() {
                if let Ok(anchor) = engine.record_anchor(&session.id) {
                    let _ = engine.timeline_mark(&session.id, &anchor);
                }
            }
        }
        "tray-reconnect" => {
            if let Some(session) = engine.session_snapshot() {
                let _ = engine.record_reconnect(&session.id, Track::Meeting);
            }
        }
        "tray-quit" => {
            if engine.session_snapshot().is_some() {
                let quit = system::message_box_yes_no(
                    "声迹",
                    "正在录音。结束并保存后退出声迹吗？选择“否”将继续录音。",
                );
                if quit {
                    if let Some(session) = engine.session_snapshot() {
                        if engine.record_stop(&session.id).is_err() {
                            show_main(app);
                            system::message_box_yes_no(
                                "声迹",
                                "录音保存失败，声迹将继续运行。请打开会议窗口查看原因。",
                            );
                            return;
                        }
                    }
                    app.exit(0);
                }
            } else {
                app.exit(0);
            }
        }
        _ => {}
    }
}
