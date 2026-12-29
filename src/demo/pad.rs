//! Ordinary printable keys are accepted only on our explicitly focused pad.
//! The separate shortcut display uses a restricted set of current key states.
mod shortcuts;
pub use shortcuts::Shortcuts;
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetFocus},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

fn label(scan: u8, extended: bool) -> Option<&'static str> {
    if extended {
        return Some(match scan {
            28 => "Num ↵",
            29 => "R Ctrl",
            53 => "Num /",
            56 => "R Alt",
            71 => "Home",
            72 => "↑",
            73 => "PgUp",
            75 => "←",
            77 => "→",
            79 => "End",
            80 => "↓",
            81 => "PgDn",
            82 => "Ins",
            83 => "Del",
            _ => return None,
        });
    }
    let rows: &[(u8, &[&str])] = &[
        (
            2,
            &[
                "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=", "Back", "Tab",
            ],
        ),
        (
            16,
            &[
                "Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "[", "]", "Enter", "Ctrl",
            ],
        ),
        (
            30,
            &[
                "A", "S", "D", "F", "G", "H", "J", "K", "L", ";", "'", "\x60", "Shift", "\\",
            ],
        ),
        (
            44,
            &[
                "Z", "X", "C", "V", "B", "N", "M", ",", ".", "/", "R Shift", "Num *", "Alt",
                "Space", "Caps",
            ],
        ),
        (
            59,
            &[
                "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "Num", "Scroll",
            ],
        ),
        (
            71,
            &[
                "Num 7", "Num 8", "Num 9", "Num −", "Num 4", "Num 5", "Num 6", "Num +", "Num 1",
                "Num 2", "Num 3", "Num 0", "Num .",
            ],
        ),
        (87, &["F11", "F12"]),
        (
            100,
            &[
                "F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23",
            ],
        ),
    ];
    rows.iter()
        .find_map(|(start, row)| row.get(scan.checked_sub(*start)? as usize).copied())
}

#[derive(Clone)]
pub struct Cap {
    pub name: &'static str,
    pub count: u8,
    pub up: bool,
}
#[derive(Default)]
struct Chord {
    caps: Vec<Cap>,
    release: Option<Instant>,
    target: usize,
    badge: usize,
    epoch: u64,
}
impl Chord {
    fn snapshot(&mut self) -> Keys {
        let elapsed = self.release.map(|t| t.elapsed().as_millis()).unwrap_or(0);
        if elapsed >= 480 {
            self.caps.clear();
            self.release = None
        }
        Keys {
            caps: self.caps.clone(),
            fade: ((480. - elapsed as f32) / 220.).clamp(0., 1.),
        }
    }

    fn key(&mut self, name: &'static str, down: bool) {
        if !down {
            if let Some(c) = self.caps.iter_mut().find(|c| c.name == name && !c.up) {
                c.up = true;
                if self.caps.iter().all(|c| c.up) {
                    self.release = Some(Instant::now())
                }
            }
            return;
        }
        if self.caps.iter().any(|c| c.name == name && !c.up) {
            return;
        }
        let mut count = 1;
        if let Some(t) = self.release.take() {
            if t.elapsed().as_millis() < 450 && self.caps.len() == 1 && self.caps[0].name == name {
                count = (self.caps[0].count + 1).min(99);
            }
            self.caps.clear();
        }
        self.caps.retain(|c| !c.up);
        if self.caps.len() < 6 {
            self.caps.push(Cap {
                name,
                count,
                up: false,
            })
        }
    }
}
#[derive(Default)]
pub struct Pad(Mutex<Chord>);
#[derive(Default, Clone)]
pub struct Keys {
    pub caps: Vec<Cap>,
    pub fade: f32,
}
impl Pad {
    pub fn clear(&self) {
        let mut s = self.0.lock().unwrap();
        if s.badge != 0 {
            unsafe {
                ShowWindowAsync(s.badge as HWND, SW_HIDE);
            }
        }
        if s.target != 0 || !s.caps.is_empty() || s.badge != 0 {
            *s = Chord {
                epoch: s.epoch.wrapping_add(1),
                ..Default::default()
            };
        }
    }
    pub fn attach_badge(&self, window: usize) {
        let mut state = self.0.lock().unwrap();
        state.badge = if state.target != 0 { window } else { 0 };
    }
    pub fn active(&self) -> bool {
        self.0.lock().unwrap().target != 0
    }
    pub fn epoch(&self) -> u64 {
        self.0.lock().unwrap().epoch
    }
    pub fn snapshot(&self) -> Keys {
        let mut s = self.0.lock().unwrap();
        if s.target == 0 && s.caps.is_empty() {
            return Keys::default();
        }
        if !safe(s.target as HWND) {
            drop(s);
            self.clear();
            return Keys::default();
        }
        s.snapshot()
    }
    pub fn activate(self: &Arc<Self>, h: HWND) -> bool {
        self.clear();
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            if pid != std::process::id() {
                return false;
            }
            SetForegroundWindow(h);
            SetFocus(h);
            if !safe(h) || GetFocus() != h {
                return false;
            }
            // Keep one reference per HWND until WM_NCDESTROY, including reactivation.
            let mut data = 0;
            if GetWindowSubclass(h, Some(target), 730, &mut data) == 0 {
                let ptr = Arc::into_raw(self.clone());
                if SetWindowSubclass(h, Some(target), 730, ptr as usize) == 0 {
                    drop(Arc::from_raw(ptr));
                    return false;
                }
            } else if data != Arc::as_ptr(self) as usize {
                return false;
            }
        }
        self.0.lock().unwrap().target = h as usize;
        true
    }
}
// The thread must still be in this exact non-text surface, with no menu,
// caret, modal, disabled window or alternate foreground target.
fn safe(h: HWND) -> bool {
    unsafe {
        if h.is_null()
            || GetForegroundWindow() != h
            || IsWindowEnabled(h) == 0
            || IsWindowVisible(h) == 0
        {
            return false;
        }
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(h, &mut pid);
        let mut g = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        pid == std::process::id()
            && thread != 0
            && GetGUIThreadInfo(thread, &mut g) != 0
            && exact_focus(h, &g)
    }
}
fn exact_focus(h: HWND, g: &GUITHREADINFO) -> bool {
    !h.is_null()
        && g.hwndActive == h
        && g.hwndFocus == h
        && g.hwndCaret.is_null()
        && g.hwndMenuOwner.is_null()
        && g.hwndMoveSize.is_null()
        && g.flags == 0
}
pub fn synthetic_chord() -> Keys {
    let mut state = Chord::default();
    for scan in [29, 31] {
        state.key(label(scan, false).unwrap(), true)
    }
    Keys {
        caps: state.caps,
        fade: 1.,
    }
}
unsafe extern "system" fn target(
    h: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _: usize,
    data: usize,
) -> isize {
    let ptr = data as *const Pad;
    let pad = unsafe { &*ptr };
    match msg {
        WM_NCDESTROY => {
            pad.clear();
            unsafe {
                RemoveWindowSubclass(h, Some(target), 730);
                drop(Arc::from_raw(ptr));
            }
        }
        WM_KILLFOCUS
        | WM_CANCELMODE
        | WM_ENTERMENULOOP
        | WM_IME_STARTCOMPOSITION
        | WM_LBUTTONDOWN
        | WM_RBUTTONDOWN
        | WM_NCLBUTTONDOWN => pad.clear(),
        WM_ACTIVATE if wp & 0xffff == WA_INACTIVE as usize => pad.clear(),
        WM_SHOWWINDOW if wp == 0 => pad.clear(),
        // Test binaries never route real keyboard input to the pad.
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP if !cfg!(test) && pad.active() => {
            if !safe(h) || matches!(wp, 0x1b | 0x5b | 0x5c | 0xe5 | 0xe7) {
                pad.clear()
            } else if let Some(name) = label((lp >> 16) as u8, lp & (1 << 24) != 0) {
                let mut s = pad.0.lock().unwrap();
                if s.target == h as usize && (lp & (1 << 30) == 0 || lp & (1 << 31) != 0) {
                    s.key(name, matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN));
                }
                if matches!(msg, WM_KEYDOWN | WM_KEYUP) {
                    return 0;
                }
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(h, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_non_text_focus_on_the_designated_surface() {
        let h = std::ptr::dangling_mut();
        let ok = GUITHREADINFO {
            hwndActive: h,
            hwndFocus: h,
            ..Default::default()
        };
        assert!(exact_focus(h, &ok));
        for unsafe_state in [
            GUITHREADINFO {
                hwndFocus: std::ptr::null_mut(),
                ..ok
            },
            GUITHREADINFO {
                hwndActive: std::ptr::null_mut(),
                ..ok
            },
            GUITHREADINFO { hwndCaret: h, ..ok },
            GUITHREADINFO {
                hwndMenuOwner: h,
                ..ok
            },
            GUITHREADINFO {
                hwndMoveSize: h,
                ..ok
            },
            GUITHREADINFO {
                flags: GUI_INMENUMODE,
                ..ok
            },
        ] {
            assert!(!exact_focus(h, &unsafe_state));
        }
    }
    #[test]
    fn invalid_target_and_pause_clear_immediately() {
        use crate::mic::{Controls, PAUSE, RUN, STOP};
        let c = Controls::default();
        for command in [PAUSE, RUN, STOP] {
            {
                let mut s = c.pad.0.lock().unwrap();
                s.target = 1;
                s.key("A", true);
            }
            let old = c.pad.epoch();
            c.set(command);
            assert!(!c.pad.active() && c.pad.snapshot().caps.is_empty() && c.pad.epoch() != old);
        }
        assert!(!safe(std::ptr::null_mut()));
    }
    #[test]
    fn names_chords_repeats_and_release() {
        for (scan, ext, expected) in [
            (30, false, "A"),
            (3, false, "2"),
            (51, false, ","),
            (42, false, "Shift"),
            (72, true, "↑"),
            (87, false, "F11"),
            (71, true, "Home"),
            (72, false, "Num 8"),
            (83, true, "Del"),
        ] {
            assert_eq!(label(scan, ext), Some(expected))
        }
        assert_eq!(label(1, false), None);
        assert_eq!(label(91, true), None);
        let mut c = Chord::default();
        for n in ["Ctrl", "Shift", "A", "A"] {
            c.key(n, true)
        }
        assert_eq!(
            c.caps.iter().map(|k| k.name).collect::<Vec<_>>(),
            ["Ctrl", "Shift", "A"]
        );
        for n in ["Shift", "Ctrl", "A"] {
            c.key(n, false)
        }
        assert!(c.release.is_some());
        c.key("S", true);
        c.key("S", false);
        c.key("S", true);
        assert_eq!(c.caps[0].count, 2);
        let p = Pad(Mutex::new(c));
        assert!(p.snapshot().caps.is_empty());
        assert!(p.0.lock().unwrap().caps.is_empty());
    }
}
