use shengji_domain::{codes, Fault};

/// Parses a human-readable combination such as `Ctrl+Shift+E`. Returns the
/// Win32 modifier mask and virtual-key code.
#[cfg(windows)]
pub fn parse_combo(combo: &str) -> Result<(u32, u32), Fault> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_F1, VK_SPACE, VK_TAB,
    };
    let parts: Vec<&str> = combo
        .split('+')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return Err(Fault::new(codes::INVALID_REQUEST, "请输入快捷键组合。"));
    }
    let mut mods = 0u32;
    let mut vk: Option<u32> = None;
    for part in parts {
        let key = part.to_ascii_lowercase();
        match key.as_str() {
            "ctrl" | "control" => mods |= 0x0002,
            "alt" => mods |= 0x0001,
            "shift" => mods |= 0x0004,
            "win" | "super" => mods |= 0x0008,
            "space" => vk = Some(VK_SPACE.0 as u32),
            "tab" => vk = Some(VK_TAB.0 as u32),
            _ => {
                if key.len() == 1 {
                    let c = key.chars().next().unwrap().to_ascii_uppercase();
                    if c.is_ascii_alphanumeric() {
                        vk = Some(c as u32);
                        continue;
                    }
                }
                if let Some(rest) = key.strip_prefix('f') {
                    if let Ok(n) = rest.parse::<u32>() {
                        if (1..=24).contains(&n) {
                            vk = Some(VK_F1.0 as u32 + n - 1);
                            continue;
                        }
                    }
                }
                return Err(Fault::new(
                    codes::INVALID_REQUEST,
                    format!("无法识别快捷键：{part}。例如 Ctrl+Shift+E。"),
                ));
            }
        }
    }
    let vk = vk.ok_or_else(|| Fault::new(codes::INVALID_REQUEST, "快捷键需要包含一个字母、数字或功能键。"))?;
    if mods == 0 {
        return Err(Fault::new(codes::INVALID_REQUEST, "全局快捷键至少需要一个修饰键（Ctrl、Alt、Shift 或 Win）。"));
    }
    Ok((mods, vk))
}

#[cfg(not(windows))]
pub fn parse_combo(_combo: &str) -> Result<(u32, u32), Fault> {
    Err(Fault::new(codes::UNSUPPORTED, "全局快捷键仅支持 Windows。"))
}

#[cfg(windows)]
pub fn can_register(combo: &str) -> Result<(), Fault> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
    };
    let (mods, vk) = parse_combo(combo)?;
    let id = 0x7E55;
    unsafe {
        RegisterHotKey(None, id, HOT_KEY_MODIFIERS(mods), vk).map_err(|_| {
            Fault::new(
                codes::BUSY,
                format!("{combo} 无法注册，可能已被系统或其他应用占用。请换一个组合键。"),
            )
        })?;
        let _ = UnregisterHotKey(None, id);
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn can_register(_combo: &str) -> Result<(), Fault> {
    Err(Fault::new(codes::UNSUPPORTED, "全局快捷键仅支持 Windows。"))
}

pub fn default_hotkeys() -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    for action in [
        shengji_domain::HotAction::Record,
        shengji_domain::HotAction::Capture,
        shengji_domain::HotAction::Note,
        shengji_domain::HotAction::Mark,
    ] {
        map.insert(action.as_str().to_string(), action.default_combo().to_string());
    }
    map
}

