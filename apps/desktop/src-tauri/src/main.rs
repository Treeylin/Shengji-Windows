#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod hooks;
mod tray;

use hooks::AppHooks;
use serde_json::Value;
use shengji_domain::{codes, Fault};
use shengji_domain::types::HotAction;
use shengji_engine::service::{Engine, EngineConfig};
use shengji_platform::global_hotkeys::GlobalHotkeys;
use shengji_platform::system;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::{Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_notification::NotificationExt;

struct AppState {
    engine: Arc<Engine>,
}

#[tauri::command]
async fn dispatch(
    window: tauri::Window,
    state: State<'_, AppState>,
    request: Value,
) -> Result<Value, String> {
    // Synchronous Tauri commands execute on the main/event-loop thread. Engine
    // hooks open windows, show native dialogs and run blocking audio work, so
    // the dispatcher must run off the main thread to avoid deadlocking the
    // window manager (for example when the main window opens Settings).
    let engine = state.engine.clone();
    let caller = window.label().to_string();
    let value = match tauri::async_runtime::spawn_blocking(move || {
        shengji_platform::system::init_com_mta();
        shengji_engine::dispatch::dispatch_for_window(&engine, &request, Some(&caller))
    })
    .await
    {
        Ok(value) => value,
        Err(error) => serde_json::json!({
            "ok": false,
            "error": {
                "code": "INTERNAL",
                "message": format!("后台操作未能完成：{error}"),
                "retryable": true,
                "retained": [],
                "traceId": "local"
            }
        }),
    };
    Ok(value)
}

#[derive(Default, Debug)]
struct Cli {
    test_library: Option<PathBuf>,
    resources: Option<PathBuf>,
    worker_job: Option<String>,
    meeting_mcp: bool,
    glossary_mcp: bool,
    read_only: bool,
    version: bool,
}

fn parse_cli() -> Result<Cli, Fault> {
    let mut cli = Cli::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--test-library" => {
                let value = args.next().ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "--test-library 需要目录"))?;
                cli.test_library = Some(PathBuf::from(value));
            }
            "--resources" => {
                let value = args.next().ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "--resources 需要目录"))?;
                cli.resources = Some(PathBuf::from(value));
            }
            "--worker-job" => {
                let value = args.next().ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "--worker-job 需要任务编号"))?;
                cli.worker_job = Some(value);
            }
            "--meeting-mcp" => cli.meeting_mcp = true,
            "--glossary-mcp" => cli.glossary_mcp = true,
            "--read-only" => cli.read_only = true,
            "--version" | "-V" => cli.version = true,
            "--help" | "-h" => {
                println!("声迹 1.0.0\n  --worker-job <id> 执行后台任务（内部）\n  --meeting-mcp [--read-only]  MCP stdio 入口\n  --glossary-mcp  MCP 术语入口\n  --resources <dir>  指定运行资源目录\n  --test-library <dir>  隔离测试库（仅 QA 构建）");
                std::process::exit(0);
            }
            _ => {}
        }
    }
    Ok(cli)
}

fn default_data_root() -> PathBuf {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(local).join("Shengji")
    } else {
        PathBuf::from("Shengji")
    }
}

fn normalize_for_compare(p: &Path) -> String {
    let absolute = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
    let canonical = std::fs::canonicalize(&absolute).unwrap_or(absolute);
    canonical.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
}

fn resolve_root(cli: &Cli) -> Result<PathBuf, Fault> {
    let default = default_data_root();
    if let Some(test) = &cli.test_library {
        if !cfg!(feature = "qa") {
            return Err(Fault::new(codes::PERMISSION_DENIED, "正式构建不接受 --test-library。"));
        }
        if !test.is_absolute() {
            return Err(Fault::new(codes::INVALID_REQUEST, "--test-library 必须是绝对路径。"));
        }
        let test_norm = normalize_for_compare(test);
        let default_norm = normalize_for_compare(&default);
        if test_norm == default_norm
            || default_norm.starts_with(&format!("{test_norm}\\"))
            || test_norm.starts_with(&format!("{default_norm}\\"))
        {
            return Err(Fault::new(codes::INVALID_REQUEST, "测试库不能与正式资料库重叠。"));
        }
        if test.exists() {
            let has_library = test.join("library.json").exists();
            let has_windows_library = test.join("Database").join("shengji.db").exists()
                || test.join("Meetings").exists();
            let has_mac_meetings = std::fs::read_dir(test)
                .map(|rd| {
                    rd.filter_map(|e| e.ok()).any(|e| {
                        let name = e.file_name();
                        let s = name.to_string_lossy();
                        s.len() == 36
                            && s.chars().filter(|c| *c == '-').count() == 4
                            && e.path().join("meeting.json").exists()
                    })
                })
                .unwrap_or(false);
            let mut entries = std::fs::read_dir(test)
                .map_err(|e| Fault::new(codes::PERMISSION_DENIED, format!("无法读取测试库目录：{e}")))?;
            let non_empty = entries.next().is_some();
            if non_empty && !has_library && !has_windows_library && !has_mac_meetings {
                return Err(Fault::new(codes::INVALID_REQUEST, "测试库必须是空目录或由声迹创建的资料库。"));
            }
        } else {
            std::fs::create_dir_all(test)
                .map_err(|e| Fault::new(codes::PERMISSION_DENIED, format!("无法创建测试库目录：{e}")))?;
        }
        return Ok(test.clone());
    }
    Ok(default)
}

fn main() {
    if let Err(fault) = run() {
        eprintln!("声迹：{}", fault.message);
        std::process::exit(1);
    }
}

fn run() -> Result<(), Fault> {
    shengji_platform::system::init_process_dpi();
    let cli = parse_cli()?;
    if cli.version {
        println!("声迹 1.0.0（构建 66 行为对齐，Windows 候选版）");
        return Ok(());
    }
    let root = resolve_root(&cli)?;
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("shengji.exe"));
    let qa = cfg!(feature = "qa");
    let make_cfg = |main_instance: bool, scheduler: bool| EngineConfig {
        data_root: root.clone(),
        resources_dir: cli.resources.clone(),
        exe_path: exe.clone(),
        qa,
        main_instance,
        enable_scheduler: scheduler,
    };
    if cli.meeting_mcp || cli.glossary_mcp {
        shengji_platform::system::init_com_mta();
        let engine = Engine::new(make_cfg(false, false))?;
        return shengji_engine::mcp::serve(engine, cli.read_only, cli.glossary_mcp);
    }
    if let Some(job_id) = &cli.worker_job {
        shengji_platform::system::init_com_mta();
        let engine = Engine::new(make_cfg(false, false))?;
        return shengji_engine::worker::run_job(&engine, job_id);
    }
    let engine = Engine::new(make_cfg(true, true))?;
    let state = AppState { engine: engine.clone() };
    let protocol_engine = engine.clone();
    let builder = tauri::Builder::default();
    // QA builds allow a second instance so layout/QA walkthroughs can run beside
    // the user's installed app; release builds keep single-instance activation.
    #[cfg(not(feature = "qa"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }));
    builder
        .plugin(tauri_plugin_notification::init())
        .register_uri_scheme_protocol("sjasset", move |_ctx, request| {
            let token = request.uri().path().trim_start_matches('/');
            let response = if let Some(image) = protocol_engine.resolve_image(token) {
                match std::fs::read(&image.path) {
                    Ok(bytes) => tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", "image/png")
                        .header("Cache-Control", "no-store")
                        .body(bytes)
                        .unwrap_or_else(|_| {
                            tauri::http::Response::builder().status(500).body(Vec::new()).unwrap()
                        }),
                    Err(_) => tauri::http::Response::builder().status(404).body(Vec::new()).unwrap(),
                }
            } else {
                tauri::http::Response::builder().status(404).body(Vec::new()).unwrap()
            };
            response
        })
        .manage(state)
        .setup(move |app| {
            let handle = app.handle().clone();
            // The recording HUD and the flash overlay are created hidden. The
            // HUD is a secondary window: its bootstrap deliberately does not
            // consume the main window's first-run guide.
            let hud = WebviewWindowBuilder::new(
                &handle,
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
            .build()?;
            if let Ok(hwnd) = hud.hwnd() {
                system::set_window_no_activate(hwnd.0 as isize, true);
                system::exclude_window_from_capture(hwnd.0 as isize);
            }
            let shutter = WebviewWindowBuilder::new(
                &handle,
                "shutter",
                WebviewUrl::App("index.html?win=shutter".into()),
            )
            .title("声迹")
            .inner_size(640.0, 480.0)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .shadow(false)
            .visible(false)
            .focused(false)
            .build()?;
            let _ = shutter.set_ignore_cursor_events(true);
            if let Ok(hwnd) = shutter.hwnd() {
                system::set_window_no_activate(hwnd.0 as isize, true);
                system::exclude_window_from_capture(hwnd.0 as isize);
            }
            let engine_for_hotkeys = engine.clone();
            let hotkeys = GlobalHotkeys::start(Box::new(move |action: HotAction| {
                hooks::handle_hotkey(&engine_for_hotkeys, action);
            }));
            let app_hooks = Arc::new(AppHooks::new(handle.clone(), engine.clone(), hotkeys.clone()));
            engine.set_hooks(app_hooks.clone());
            // Toast clicks are delivered by the notification plugin on its own
            // background thread. Routing reuses the same `open_route` path as
            // `app.activate`, so the main window opens the notified meeting.
            match handle.notification().on_action({
                let hooks = app_hooks.clone();
                move |performed| hooks::handle_notification_action(&hooks, performed)
            }) {
                Ok(()) => hooks::log_notify_event(&engine, "native=plugin_ready action_handler=registered"),
                Err(error) => hooks::log_notify_event(
                    &engine,
                    &format!("native=plugin_ready action_handler=register_failed error={error}"),
                ),
            }
            if let Err(fault) = shengji_engine::mcp::start_bridge(engine.clone()) {
                eprintln!("MCP 桥接服务启动失败：{}", fault.message);
            }
            if let Ok(prefs) = engine.read_preferences() {
                match hotkeys.replace_all(prefs.hotkeys.clone()) {
                    Ok(results) => {
                        let mut issue: Option<String> = None;
                        for (action, result) in results {
                            if let Err(fault) = result {
                                eprintln!("快捷键 {action} 注册失败：{}", fault.message);
                                if issue.is_none() {
                                    issue = Some(fault.message);
                                }
                            }
                        }
                        engine.set_hotkey_issue(issue);
                    }
                    Err(fault) => eprintln!("快捷键初始化失败：{}", fault.message),
                }
            }
            tray::setup(&handle, engine.clone())?;
            start_event_pump(handle.clone(), engine.clone());
            if let Some(window) = handle.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                match window.label() {
                    "main" => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    "hud" | "shutter" => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    _ => {}
                }
            }
        })
        .invoke_handler(tauri::generate_handler![dispatch])
        .run(tauri::generate_context!())
        .map_err(|e| Fault::new(codes::INTERNAL, format!("声迹运行失败：{e}")))?;
    Ok(())
}

fn start_event_pump(app: tauri::AppHandle, engine: Arc<Engine>) {
    let mut last = engine
        .store
        .read(|conn| Ok(shengji_store::last_seq(conn)))
        .unwrap_or(0);
    std::thread::Builder::new()
        .name("sj-event-pump".into())
        .spawn(move || loop {
            match engine
                .store
                .read(|conn| shengji_store::read_outbox_after(conn, last, 500))
            {
                Ok(events) => {
                    for event in events {
                        last = event.seq;
                        let _ = app.emit("sj-event", event);
                    }
                }
                Err(_) => {}
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
        })
        .ok();
}
