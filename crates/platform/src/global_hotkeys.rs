use shengji_domain::{codes, Fault, HotAction};
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Duration;

enum Cmd {
    Set {
        action: HotAction,
        combo: String,
        reply: Sender<Result<(), Fault>>,
    },
    ReplaceAll {
        hotkeys: BTreeMap<String, String>,
        reply: Sender<Vec<(String, Result<(), Fault>)>>,
    },
}

pub struct GlobalHotkeys {
    tx: Sender<Cmd>,
}

impl GlobalHotkeys {
    pub fn start(callback: Box<dyn Fn(HotAction) + Send + Sync + 'static>) -> Arc<Self> {
        let (tx, rx) = channel::<Cmd>();
        let _ = std::thread::Builder::new()
            .name("sj-hotkeys".into())
            .spawn(move || hotkey_thread(rx, callback));
        Arc::new(Self { tx })
    }

    pub fn set(&self, action: HotAction, combo: &str) -> Result<(), Fault> {
        let (reply, rx) = channel();
        self.tx
            .send(Cmd::Set {
                action,
                combo: combo.to_string(),
                reply,
            })
            .map_err(|_| Fault::new(codes::INTERNAL, "快捷键服务已停止。"))?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| Fault::new(codes::INTERNAL, "快捷键服务没有响应。"))?
    }

    pub fn replace_all(
        &self,
        hotkeys: BTreeMap<String, String>,
    ) -> Result<Vec<(String, Result<(), Fault>)>, Fault> {
        let (reply, rx) = channel();
        self.tx
            .send(Cmd::ReplaceAll { hotkeys, reply })
            .map_err(|_| Fault::new(codes::INTERNAL, "快捷键服务已停止。"))?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| Fault::new(codes::INTERNAL, "快捷键服务没有响应。"))
    }
}

#[cfg(windows)]
fn hotkey_thread(rx: std::sync::mpsc::Receiver<Cmd>, callback: Box<dyn Fn(HotAction) + Send + Sync + 'static>) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY,
    };
    let actions = [
        HotAction::Record,
        HotAction::Capture,
        HotAction::Note,
        HotAction::Mark,
    ];
    let id_for = |action: HotAction| -> i32 {
        0x7100 + actions.iter().position(|a| *a == action).unwrap_or(0) as i32
    };
    let action_for = |id: i32| -> Option<HotAction> {
        actions.iter().copied().find(|a| id_for(*a) == id)
    };
    let mut current: BTreeMap<HotAction, (String, u32, u32)> = BTreeMap::new();
    let register = |action: HotAction, combo: &str| -> Result<(u32, u32), Fault> {
        let (mods, vk) = crate::hotkeys::parse_combo(combo)?;
        unsafe {
            RegisterHotKey(None, id_for(action), HOT_KEY_MODIFIERS(mods), vk).map_err(|_| {
                Fault::new(
                    codes::BUSY,
                    format!("{combo} 无法注册，可能已被系统或其他应用占用。请换一个组合键。"),
                )
            })?;
        }
        Ok((mods, vk))
    };
    let mut msg = MSG::default();
    loop {
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                Cmd::Set { action, combo, reply } => {
                    let old = current.remove(&action);
                    if old.is_some() {
                        unsafe {
                            let _ = UnregisterHotKey(None, id_for(action));
                        }
                    }
                    match register(action, &combo) {
                        Ok((mods, vk)) => {
                            current.insert(action, (combo, mods, vk));
                            let _ = reply.send(Ok(()));
                        }
                        Err(fault) => {
                            if let Some((old_combo, om, ovk)) = old {
                                if let Ok((m, v)) = crate::hotkeys::parse_combo(&old_combo) {
                                    unsafe {
                                        let _ = RegisterHotKey(
                                            None,
                                            id_for(action),
                                            HOT_KEY_MODIFIERS(m),
                                            v,
                                        );
                                    }
                                    current.insert(action, (old_combo, m, v));
                                } else {
                                    let _ = (om, ovk);
                                }
                            }
                            let _ = reply.send(Err(fault));
                        }
                    }
                }
                Cmd::ReplaceAll { hotkeys, reply } => {
                    for (action, _) in current.iter() {
                        unsafe {
                            let _ = UnregisterHotKey(None, id_for(*action));
                        }
                    }
                    current.clear();
                    let mut results = Vec::new();
                    for action in actions {
                        if let Some(combo) = hotkeys.get(action.as_str()) {
                            match register(action, combo) {
                                Ok((mods, vk)) => {
                                    current.insert(action, (combo.clone(), mods, vk));
                                    results.push((action.as_str().to_string(), Ok(())));
                                }
                                Err(fault) => results.push((action.as_str().to_string(), Err(fault))),
                            }
                        }
                    }
                    let _ = reply.send(results);
                }
            }
        }
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_HOTKEY {
                    if let Some(action) = action_for(msg.wParam.0 as i32) {
                        callback(action);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(not(windows))]
fn hotkey_thread(rx: std::sync::mpsc::Receiver<Cmd>, _callback: Box<dyn Fn(HotAction) + Send + Sync + 'static>) {
    for cmd in rx {
        match cmd {
            Cmd::Set { reply, .. } => {
                let _ = reply.send(Err(Fault::new(codes::UNSUPPORTED, "全局快捷键仅支持 Windows。")));
            }
            Cmd::ReplaceAll { reply, .. } => {
                let _ = reply.send(Vec::new());
            }
        }
    }
}
