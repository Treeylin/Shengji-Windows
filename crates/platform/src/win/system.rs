use super::{from_wide, wide};
use shengji_domain::{codes, Fault};
use std::ffi::c_void;
use std::path::Path;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HGLOBAL, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC, HMONITOR, MONITORINFOEXW,
    MONITOR_FROM_FLAGS,
};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
    TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, MDT_EFFECTIVE_DPI,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOW;

pub fn init_process_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn init_com_mta() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: i32,
    pub work_height: i32,
    pub primary: bool,
    pub scale: f64,
}

pub fn displays() -> Vec<DisplayInfo> {
    unsafe extern "system" fn callback(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        let list = &mut *(data.0 as *mut Vec<DisplayInfo>);
        if let Some(info) = monitor_info(monitor) {
            list.push(info);
        }
        windows::core::BOOL(1)
    }
    let mut list: Vec<DisplayInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(callback),
            LPARAM((&mut list as *mut Vec<DisplayInfo>) as isize),
        );
    }
    list
}

fn monitor_info(monitor: HMONITOR) -> Option<DisplayInfo> {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(monitor, &mut info.monitorInfo as *mut _ as *mut _).as_bool() {
            return None;
        }
        let mut dx = 96u32;
        let mut dy = 96u32;
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let r = info.monitorInfo.rcMonitor;
        let w = info.monitorInfo.rcWork;
        Some(DisplayInfo {
            id: from_wide(&info.szDevice),
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
            work_x: w.left,
            work_y: w.top,
            work_width: w.right - w.left,
            work_height: w.bottom - w.top,
            primary: (info.monitorInfo.dwFlags & 1) != 0,
            scale: dx as f64 / 96.0,
        })
    }
}

#[derive(Clone, Debug)]
pub struct CursorInfo {
    pub x: i32,
    pub y: i32,
    pub display_id: String,
    pub display: DisplayInfo,
}

pub fn cursor_info() -> Result<CursorInfo, Fault> {
    unsafe {
        let mut pt = POINT::default();
        windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法读取鼠标位置：{e}")))?;
        let monitor = MonitorFromPoint(pt, MONITOR_FROM_FLAGS(2)); // MONITOR_DEFAULTTONEAREST
        let info = monitor_info(monitor)
            .ok_or_else(|| Fault::new(codes::SOURCE_UNAVAILABLE, "无法识别鼠标所在显示器"))?;
        Ok(CursorInfo {
            x: pt.x,
            y: pt.y,
            display_id: info.id.clone(),
            display: info,
        })
    }
}

pub fn display_by_id(id: &str) -> Option<DisplayInfo> {
    displays().into_iter().find(|d| d.id == id)
}

pub fn exclude_window_from_capture(hwnd: isize) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(
            HWND(hwnd as *mut c_void),
            windows::Win32::UI::WindowsAndMessaging::WDA_EXCLUDEFROMCAPTURE,
        );
    }
}

pub fn show_window_no_activate(hwnd: isize) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
            HWND(hwnd as *mut c_void),
            SW_SHOW,
        );
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
            HWND(hwnd as *mut c_void),
            None,
            0,
            0,
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE
                | windows::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW,
        );
    }
}

pub fn set_window_no_activate(hwnd: isize, no_activate: bool) {
    unsafe {
        let hwnd = HWND(hwnd as *mut c_void);
        let ex = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE,
        );
        let flag = windows::Win32::UI::WindowsAndMessaging::WS_EX_NOACTIVATE.0 as isize;
        let updated = if no_activate { ex | flag } else { ex & !flag };
        let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
            hwnd,
            windows::Win32::UI::WindowsAndMessaging::GWL_EXSTYLE,
            updated,
        );
    }
}

pub fn message_box_yes_no(title: &str, text: &str) -> bool {
    let text = wide(text);
    let title = wide(title);
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
            None,
            windows::core::PCWSTR(text.as_ptr()),
            windows::core::PCWSTR(title.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::MB_YESNO
                | windows::Win32::UI::WindowsAndMessaging::MB_ICONQUESTION
                | windows::Win32::UI::WindowsAndMessaging::MB_TOPMOST,
        )
            == windows::Win32::UI::WindowsAndMessaging::IDYES
    }
}

pub fn foreground_window() -> isize {
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize
    }
}

pub fn set_foreground(hwnd: isize) {
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(HWND(
            hwnd as *mut c_void,
        ));
    }
}

pub fn reveal_in_explorer(path: &Path) -> Result<(), Fault> {
    let arg = if path.is_dir() {
        format!("\"{}\"", path.display())
    } else {
        format!("/select,\"{}\"", path.display())
    };
    let op = wide("open");
    let file = wide("explorer.exe");
    let params = wide(&arg);
    unsafe {
        let result = ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(params.as_ptr()),
            None,
            SW_SHOWNORMAL,
        );
        if result.0 as usize <= 32 {
            return Err(Fault::new(
                codes::NOT_FOUND,
                "无法在资源管理器中定位该文件。",
            ));
        }
    }
    Ok(())
}

pub fn open_path(path: &Path) -> Result<(), Fault> {
    let op = wide("open");
    let file = wide(&path.display().to_string());
    unsafe {
        let result = ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
        if result.0 as usize <= 32 {
            return Err(Fault::new(
                codes::NOT_FOUND,
                "系统没有可用于打开该文件的程序，或文件已不存在。",
            ));
        }
    }
    Ok(())
}

pub fn open_uri(uri: &str) -> Result<(), Fault> {
    let op = wide("open");
    let file = wide(uri);
    unsafe {
        let result = ShellExecuteW(
            None,
            PCWSTR(op.as_ptr()),
            PCWSTR(file.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
        if result.0 as usize <= 32 {
            return Err(Fault::new(codes::INTERNAL, "无法打开系统设置页面。"));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn recycle_path(path: &Path) -> Result<(), Fault> {
    use windows::Win32::UI::Shell::{SHFILEOPSTRUCTW, SHFileOperationW, FO_DELETE};
    use windows::Win32::UI::Shell::{
        FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_NOCONFIRMATION, FOF_SILENT,
    };
    let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
    from.push(0);
    from.push(0);
    let mut op = SHFILEOPSTRUCTW::default();
    op.wFunc = FO_DELETE;
    op.pFrom = windows::core::PCWSTR(from.as_ptr());
    op.fFlags = (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0) as u16;
    let result = unsafe { SHFileOperationW(&mut op) };
    if result != 0 {
        return Err(Fault::new(
            codes::BUSY,
            "无法把录音移入回收站，请检查文件是否仍被占用后重试。",
        ));
    }
    Ok(())
}

use std::os::windows::ffi::OsStrExt;

pub fn copy_text(text: &str) -> Result<(), Fault> {
    unsafe {
        for _ in 0..10 {
            if OpenClipboard(None).is_ok() {
                let result = (|| -> Result<(), Fault> {
                    EmptyClipboard()
                        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法清空剪贴板：{e}")))?;
                    let w = wide(text);
                    let bytes = w.len() * 2;
                    let h: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes)
                        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法分配剪贴板内存：{e}")))?;
                    let ptr = GlobalLock(h);
                    if ptr.is_null() {
                        return Err(Fault::new(codes::INTERNAL, "无法锁定剪贴板内存"));
                    }
                    std::ptr::copy_nonoverlapping(w.as_ptr() as *const u8, ptr as *mut u8, bytes);
                    let _ = GlobalUnlock(h);
                    SetClipboardData(13, Some(HANDLE(h.0)))
                        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法写入剪贴板：{e}")))?;
                    Ok(())
                })();
                let _ = CloseClipboard();
                return result;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    Err(Fault::new(codes::BUSY, "剪贴板正被其他程序使用，请重试。"))
}

#[derive(Clone, Debug)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    pub created: Option<u64>,
}

pub fn processes() -> Vec<ProcessInfo> {
    let mut out = Vec::new();
    unsafe {
        let snapshot = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            Ok(s) => s,
            Err(_) => return out,
        };
        let mut entry = PROCESSENTRY32W::default();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let name = from_wide(&entry.szExeFile);
                let created = process_creation_time(entry.th32ProcessID);
                out.push(ProcessInfo {
                    pid: entry.th32ProcessID,
                    parent_pid: entry.th32ParentProcessID,
                    name,
                    created,
                });
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    out
}

fn process_creation_time(pid: u32) -> Option<u64> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut creation = windows::Win32::Foundation::FILETIME::default();
        let mut exit = windows::Win32::Foundation::FILETIME::default();
        let mut kernel = windows::Win32::Foundation::FILETIME::default();
        let mut user = windows::Win32::Foundation::FILETIME::default();
        let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user).is_ok();
        let _ = CloseHandle(handle);
        if ok {
            Some(((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct TargetProcess {
    pub root_pid: u32,
    pub root_name: String,
    pub pids: Vec<u32>,
    pub created: Option<u64>,
}

/// Finds a target process tree by executable name. Returns the tree whose root
/// has the most descendants; parent/child overlap always resolves to one tree.
pub fn find_process_tree(names: &[String]) -> Option<TargetProcess> {
    let names: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    let all = processes();
    let mut best: Option<TargetProcess> = None;
    for p in &all {
        if !names.contains(&p.name.to_ascii_lowercase()) {
            continue;
        }
        let mut pids = vec![p.pid];
        let mut index = 0;
        while index < pids.len() {
            let current = pids[index];
            for child in &all {
                if child.parent_pid == current && !pids.contains(&child.pid) {
                    pids.push(child.pid);
                }
            }
            index += 1;
        }
        let candidate = TargetProcess {
            root_pid: p.pid,
            root_name: p.name.clone(),
            pids,
            created: p.created,
        };
        let better = best
            .as_ref()
            .map(|b| candidate.pids.len() > b.pids.len())
            .unwrap_or(true);
        if better {
            best = Some(candidate);
        }
    }
    best
}

pub fn process_by_pid(pid: u32) -> Option<ProcessInfo> {
    processes().into_iter().find(|p| p.pid == pid)
}

pub fn default_audio_summary() -> String {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let input = host
        .default_input_device()
        .and_then(|d| d.name().ok())
        .unwrap_or_else(|| "未找到默认输入设备".to_string());
    let output = host
        .default_output_device()
        .and_then(|d| d.name().ok())
        .unwrap_or_else(|| "未找到默认输出设备".to_string());
    format!("输入：{input}；输出：{output}")
}

pub fn default_input_device_name() -> Option<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    cpal::default_host().default_input_device().and_then(|d| d.name().ok())
}

pub fn default_output_device_name() -> Option<String> {
    use cpal::traits::{DeviceTrait, HostTrait};
    cpal::default_host().default_output_device().and_then(|d| d.name().ok())
}

// ---------------------------------------------------------------------------
// DPAPI protected secret store
// ---------------------------------------------------------------------------

pub struct SecretStore {
    path: std::path::PathBuf,
}

impl SecretStore {
    pub fn new(root: &Path) -> Self {
        Self {
            path: root.join("secrets.dat"),
        }
    }

    fn load(&self) -> Result<serde_json::Map<String, serde_json::Value>, Fault> {
        if !self.path.exists() {
            return Ok(serde_json::Map::new());
        }
        let bytes = std::fs::read(&self.path)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法读取凭据文件：{e}")))?;
        let protected = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            String::from_utf8_lossy(&bytes).trim(),
        )
        .map_err(|_| Fault::new(codes::INTERNAL, "凭据文件已损坏"))?;
        let plain = dpapi_unprotect(&protected)?;
        let map: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&plain)
            .map_err(|_| Fault::new(codes::INTERNAL, "凭据内容无法解析"))?;
        Ok(map)
    }

    fn save(&self, map: &serde_json::Map<String, serde_json::Value>) -> Result<(), Fault> {
        let plain = serde_json::to_vec(map)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法序列化凭据：{e}")))?;
        let protected = dpapi_protect(&plain)?;
        let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &protected);
        let tmp = self.path.with_extension("dat.tmp");
        std::fs::write(&tmp, encoded.as_bytes())
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法写入凭据文件：{e}")))?;
        std::fs::rename(&tmp, &self.path)
            .map_err(|e| Fault::new(codes::INTERNAL, format!("无法替换凭据文件：{e}")))?;
        Ok(())
    }

    pub fn set(&self, key: &str, value: &str) -> Result<(), Fault> {
        let mut map = self.load()?;
        map.insert(key.to_string(), serde_json::Value::String(value.to_string()));
        self.save(&map)
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, Fault> {
        let map = self.load()?;
        Ok(map
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()))
    }

    pub fn delete(&self, key: &str) -> Result<(), Fault> {
        let mut map = self.load()?;
        map.remove(key);
        self.save(&map)
    }

    pub fn has(&self, key: &str) -> bool {
        self.load().map(|m| m.contains_key(key)).unwrap_or(false)
    }
}

fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, Fault> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: plain.len() as u32,
            pbData: plain.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(
            &input,
            PCWSTR(wide("Shengji local secret").as_ptr()),
            None,
            None,
            None,
            0x1, // CRYPTPROTECT_UI_FORBIDDEN
            &mut out,
        )
        .map_err(|e| Fault::new(codes::INTERNAL, format!("系统拒绝保护凭据：{e}")))?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out.pbData as *mut c_void,
        )));
        Ok(bytes)
    }
}

pub fn protect_bytes(plain: &[u8]) -> Result<Vec<u8>, Fault> {
    dpapi_protect(plain)
}

pub fn unprotect_bytes(protected: &[u8]) -> Result<Vec<u8>, Fault> {
    dpapi_unprotect(protected)
}

fn dpapi_unprotect(protected: &[u8]) -> Result<Vec<u8>, Fault> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: protected.len() as u32,
            pbData: protected.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            0x1,
            &mut out,
        )
        .map_err(|e| Fault::new(codes::INTERNAL, format!("无法解密凭据（可能属于其他 Windows 用户）：{e}")))?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            out.pbData as *mut c_void,
        )));
        Ok(bytes)
    }
}

pub fn diag_environment() -> serde_json::Value {
    let os = std::env::var("OS").unwrap_or_default();
    serde_json::json!({
        "os": os,
        "arch": std::env::consts::ARCH,
        "family": std::env::consts::OS,
        "displays": displays(),
        "audio": default_audio_summary(),
        "appVersion": env!("CARGO_PKG_VERSION"),
    })
}
