use std::{ptr::null_mut, sync::mpsc, thread};
use windows_sys::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub const DEFAULTS: [&str; 6] = ["Ctrl + Shift + A", "F2", "F3", "F4", "Ctrl + H", "Ctrl + N"];
pub const LABELS: [&str; 6] = [
    "开始截图",
    "滚动长图",
    "录屏",
    "提取文字",
    "剪贴板历史",
    "新建便签",
];

fn parts(label: &str) -> Option<(u32, u32)> {
    let (mut flags, mut key) = (0, None);
    for token in label.split(" + ") {
        if key.is_some() {
            return None;
        }
        match token {
            "Ctrl" => flags |= MOD_CONTROL,
            "Shift" => flags |= MOD_SHIFT,
            "Alt" => flags |= MOD_ALT,
            _ if token.len() == 1 && token.as_bytes()[0].is_ascii_alphanumeric() => {
                key = Some(token.as_bytes()[0].to_ascii_uppercase() as u32)
            }
            _ => {
                let n = token.strip_prefix('F')?.parse::<u32>().ok()?;
                if !(1..=12).contains(&n) {
                    return None;
                }
                key = Some(VK_F1 as u32 + n - 1)
            }
        }
    }
    Some((flags, key?))
}
pub fn valid(label: &str, global: bool) -> bool {
    let Some((flags, vk)) = parts(label) else {
        return false;
    };
    (flags & (MOD_CONTROL | MOD_ALT) != 0 || (!global && vk >= VK_F2 as u32))
        && !matches!(
            label,
            "Alt + F4"
                | "Ctrl + C"
                | "Ctrl + S"
                | "Ctrl + V"
                | "Ctrl + X"
                | "Ctrl + Z"
                | "Ctrl + Y"
                | "Ctrl + Shift + Z"
                | "Ctrl + F"
                | "Ctrl + A"
                | "F10"
        )
}
pub fn event(e: &gpui::KeyDownEvent) -> String {
    let m = e.keystroke.modifiers;
    if m.platform || m.function {
        return String::new();
    }
    let mut key = String::new();
    if m.control {
        key.push_str("Ctrl + ")
    }
    if m.alt {
        key.push_str("Alt + ")
    }
    if m.shift {
        key.push_str("Shift + ")
    }
    key.push_str(&e.keystroke.key.to_ascii_uppercase());
    key
}

pub struct Hotkey {
    pub label: Option<String>,
    requested: String,
    thread_id: u32,
    worker: Option<thread::JoinHandle<()>>,
    tx: async_channel::Sender<()>,
    isolated: bool,
}
impl Hotkey {
    #[cfg(test)]
    pub fn message_thread(&self) -> u32 {
        self.thread_id
    }
    pub fn register(
        requested: Option<&str>,
        isolated: bool,
    ) -> (Self, async_channel::Receiver<()>) {
        let (tx, rx) = async_channel::bounded(1);
        let mut key = Self::inactive(tx, isolated);
        if let Some(label) = requested {
            key.enable(label);
        }
        (key, rx)
    }

    // Keep the event channel alive while the capture plugin is absent.
    fn inactive(tx: async_channel::Sender<()>, isolated: bool) -> Self {
        Self {
            label: None,
            requested: String::new(),
            thread_id: 0,
            worker: None,
            tx,
            isolated,
        }
    }
    pub fn disable(&mut self) {
        *self = Self::inactive(self.tx.clone(), self.isolated);
    }
    pub fn enable(&mut self, label: &str) {
        *self = Self::start(label, self.tx.clone(), self.isolated, true);
    }
    // Reserve the new chord before releasing the old one.
    pub fn change(&mut self, requested: &str) -> bool {
        if self.label.as_deref() == Some(requested) {
            self.requested = requested.into();
            return true;
        }
        let new = Self::start(requested, self.tx.clone(), self.isolated, false);
        if new.label.is_none() {
            return false;
        }
        *self = new;
        true
    }
    fn start(
        requested: &str,
        tx: async_channel::Sender<()>,
        isolated: bool,
        fallback: bool,
    ) -> Self {
        let (ready, wait) = mpsc::sync_channel(1);
        let sender = tx.clone();
        let mut choices = vec![requested.to_owned()];
        if fallback {
            for label in [
                DEFAULTS[0],
                "Ctrl + Shift + X",
                "Ctrl + Alt + A",
                "Ctrl + Shift + F9",
            ] {
                if label != requested {
                    choices.push(label.into())
                }
            }
        }
        let worker = thread::spawn(move || unsafe {
            let mut msg = MSG::default();
            PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
            let choice = choices.into_iter().find(|s| {
                valid(s, true)
                    && parts(s).is_some_and(|(mods, key)| {
                        isolated || RegisterHotKey(null_mut(), 1, mods | MOD_NOREPEAT, key) != 0
                    })
            });
            let ok = choice.is_some();
            let _ = ready.send((GetCurrentThreadId(), choice));
            if !ok {
                return;
            }
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY && msg.wParam == 1 {
                    let _ = sender.try_send(());
                }
            }
            if !isolated {
                UnregisterHotKey(null_mut(), 1);
            }
        });
        let (thread_id, label) = wait.recv().unwrap_or_default();
        Self {
            label,
            requested: requested.into(),
            thread_id,
            worker: Some(worker),
            tx,
            isolated,
        }
    }
    pub fn conflict(&self) -> bool {
        self.label.as_deref() != Some(self.requested.as_str())
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        if self.label.is_some() {
            unsafe {
                PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0);
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_and_reinstalling_capture_releases_the_worker() {
        let (mut key, rx) = Hotkey::register(None, true);
        assert!(key.label.is_none() && key.worker.is_none());
        for _ in 0..2 {
            key.enable(DEFAULTS[0]);
            assert_eq!(key.label.as_deref(), Some(DEFAULTS[0]));
            key.disable();
            assert!(key.label.is_none() && key.worker.is_none() && !rx.is_closed());
        }
    }
    #[test]
    fn changing_keys_preserves_receiver() {
        let (mut key, rx) = Hotkey::register(Some(DEFAULTS[0]), true);
        assert!(key.change("Ctrl + Alt + G"));
        assert!(!key.change("Shift + A"));
        assert_eq!(key.label.as_deref(), Some("Ctrl + Alt + G"));
        unsafe { assert_ne!(PostThreadMessageW(key.thread_id, WM_HOTKEY, 1, 0), 0) }
        assert!(rx.recv_blocking().is_ok());
    }
    #[test]
    #[ignore = "temporarily registers system-wide shortcuts"]
    fn actual_global_conflict_and_alternative() {
        unsafe {
            // Either this test or a pre-existing holder now occupies the preferred chord.
            let held = RegisterHotKey(null_mut(), 73, MOD_CONTROL | MOD_SHIFT, VK_A as u32) != 0;
            let (key, rx) = Hotkey::register(Some(DEFAULTS[0]), false);
            if held {
                UnregisterHotKey(null_mut(), 73);
            }
            assert!(key.conflict());
            println!("fallback = {:?}", key.label);
            assert!(key.label.is_some());
            for _ in 0..2 {
                assert_ne!(PostThreadMessageW(key.thread_id, WM_HOTKEY, 1, 0), 0);
                rx.recv_blocking().unwrap();
            }
            drop(key);
            if held {
                let (primary, _) = Hotkey::register(Some(DEFAULTS[0]), false);
                assert!(!primary.conflict());
            }
        }
    }
}

#[test]
fn editor_undo_and_redo_are_reserved() {
    for key in ["Ctrl + Shift + Z", "Ctrl + Z", "Ctrl + Y"] {
        assert!(!valid(key, false) && !valid(key, true));
    }
}
