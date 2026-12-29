//! Sample only named shortcuts during an opted-in recording. No system hook,
//! event history, character translation, input injection or interception.
use super::{Chord, Keys};
use crate::geometry::Rect;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

#[derive(Default)]
pub struct Shortcuts(Chord);

impl Shortcuts {
    pub fn clear(&mut self) {
        self.0 = Chord::default();
    }

    pub fn snapshot(&mut self) -> Keys {
        self.0.snapshot()
    }

    #[cfg(not(test))]
    pub fn sample(&mut self, area: Rect, _: u32) {
        use windows_sys::Win32::{Foundation::RECT, UI::WindowsAndMessaging::*};
        unsafe {
            let window = GetForegroundWindow();
            let mut pid = 0;
            let mut r = RECT::default();
            if window.is_null()
                || GetWindowThreadProcessId(window, &mut pid) == 0
                || pid == std::process::id()
                || IsWindowVisible(window) == 0
                || IsIconic(window) != 0
                || GetWindowRect(window, &mut r) == 0
                || area
                    .intersection(Rect::new(r.left, r.top, r.right, r.bottom))
                    .is_none()
            {
                self.clear();
                return;
            }
            self.update(window as usize, |vk| GetAsyncKeyState(i32::from(vk)) < 0);
            if GetForegroundWindow() != window {
                self.clear();
            }
        }
    }

    // Only the state source is synthetic. Recognition, release, fading,
    // compositing and video encoding are shared with the shipped application.
    #[cfg(test)]
    pub fn sample(&mut self, _: Rect, frame: u32) {
        self.update(1, |vk| frame < 4 && matches!(vk, VK_CONTROL | VK_S));
    }

    fn update(&mut self, target: usize, mut down: impl FnMut(u16) -> bool) {
        if self.0.target != target {
            self.clear();
            self.0.target = target;
        }
        let ctrl = down(VK_CONTROL);
        let alt = down(VK_MENU);
        let win = down(VK_LWIN) || down(VK_RWIN);
        let shift = down(VK_SHIFT);
        let chord = &mut self.0;
        for (name, pressed) in [("Ctrl", ctrl), ("Alt", alt), ("Win", win), ("Shift", shift)] {
            chord.key(name, pressed);
        }
        for (vk, name) in [
            (VK_LEFT, "←"),
            (VK_UP, "↑"),
            (VK_RIGHT, "→"),
            (VK_DOWN, "↓"),
            (VK_HOME, "Home"),
            (VK_END, "End"),
            (VK_PRIOR, "PgUp"),
            (VK_NEXT, "PgDn"),
            (VK_TAB, "Tab"),
            (VK_RETURN, "Enter"),
            (VK_BACK, "Back"),
            (VK_DELETE, "Del"),
            (VK_INSERT, "Ins"),
            (VK_SPACE, "Space"),
        ] {
            chord.key(name, down(vk));
        }
        for (n, name) in [
            "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
        ]
        .into_iter()
        .enumerate()
        {
            chord.key(name, down(VK_F1 + n as u16));
        }
        // Do not query ordinary typing, Shift+letter, or AltGr text input.
        let command = (ctrl || alt || win) && !(ctrl && alt);
        for (n, name) in [
            "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q",
            "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
        ]
        .into_iter()
        .enumerate()
        {
            chord.key(name, command && down(VK_A + n as u16));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quick_shortcut_survives_release_but_not_a_focus_change() {
        let mut keys = Shortcuts::default();
        keys.update(1, |k| [VK_CONTROL, VK_SHIFT, VK_S].contains(&k));
        keys.update(1, |_| false);
        let shot = keys.snapshot();
        assert_eq!(
            shot.caps.iter().map(|c| c.name).collect::<Vec<_>>(),
            ["Ctrl", "Shift", "S"]
        );
        assert!(shot.caps.iter().all(|c| c.up));
        keys.update(2, |_| false);
        assert!(keys.snapshot().caps.is_empty());
        keys.update(2, |k| k == VK_F5);
        assert_eq!(keys.snapshot().caps[0].name, "F5");
        keys.clear();
        assert!(keys.snapshot().caps.is_empty());
    }
    #[test]
    fn no_printable_key_queries_for_typing_or_altgr() {
        for modifiers in [&[][..], &[VK_SHIFT], &[VK_MENU, VK_CONTROL]] {
            let mut keys = Shortcuts::default();
            keys.update(1, |k| {
                assert!(!(VK_0..=VK_Z).contains(&k));
                modifiers.contains(&k)
            });
        }
    }
}
