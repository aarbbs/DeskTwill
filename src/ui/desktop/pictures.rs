//! One on-demand picture window per launcher. Only a path crosses WM_COPYDATA.
//! The parent owns the process handle. The child never owns a second tray or profile.
use super::*;
use std::process::{Child, Command};

pub const TITLE: &str = "DeskTwill · 看图与编辑";
const HOST: &str = "DeskTwill.PictureHost";
const WINDOW: &str = "DeskTwill.PictureWindow";
const SIGNAL: u32 = WM_APP + 0x53b;

pub enum Event {
    Ready(usize),
    Stay(usize),
    Seen(usize),
    Tools(usize),
    GuideDismissed,
}

pub fn active() -> bool {
    parent().is_some() || cfg!(test) && std::env::var_os("DESKTWILL_VIEWER_SAMPLE").is_some()
}

fn parent() -> Option<usize> {
    static OWNER: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *OWNER.get_or_init(|| {
        #[cfg(test)]
        let handle = std::env::var("DESKTWILL_TEST_PICTURE").ok()?.parse().ok()?;
        #[cfg(not(test))]
        let handle = {
            let mut args = std::env::args_os().skip(1);
            if args.next()? != "--picture-window" {
                return None;
            }
            args.next()?.to_str()?.parse().ok()?
        };
        Some(handle)
    })
}

pub fn valid_parent() -> bool {
    parent()
        .is_none_or(|h| h != 0 && unsafe { GetPropW(h as HWND, wide(HOST).as_ptr()) == h as HWND })
}

pub(super) fn mark(h: HWND, picture: bool) {
    unsafe {
        SetPropW(h, wide(if picture { WINDOW } else { HOST }).as_ptr(), h);
    }
}
pub(super) fn unmark(h: HWND) {
    unsafe {
        RemovePropW(h, wide(HOST).as_ptr());
        RemovePropW(h, wide(WINDOW).as_ptr());
    }
}

pub fn spawn(owner: HWND, seen: bool) -> Result<Child> {
    let mut cmd = Command::new(std::env::current_exe()?);
    #[cfg(test)]
    {
        ensure!(
            test_desktop() == Some(true),
            "仅允许在隔离桌面测试看图窗口。"
        );
        cmd.args([
            "--exact",
            "ui::smoke::gpui_synthetic_desktop",
            "--ignored",
            "--nocapture",
        ])
        .env("DESKTWILL_TEST_PICTURE", (owner as usize).to_string());
    }
    #[cfg(not(test))]
    {
        cmd.arg("--picture-window")
            .arg((owner as usize).to_string());
        if crate::ui::inspection_dir().is_some() {
            cmd.arg("--preview");
        }
    }
    cmd.env("DESKTWILL_PICTURE_SEEN", if seen { "1" } else { "0" });
    Ok(cmd.spawn()?)
}

pub fn owns(h: usize, pid: u32) -> bool {
    let mut actual = 0;
    unsafe {
        h != 0
            && GetWindowThreadProcessId(h as HWND, &mut actual) != 0
            && actual == pid
            && GetPropW(h as HWND, wide(WINDOW).as_ptr()) == h as HWND
    }
}

pub(super) fn event(msg: u32, wp: usize, lp: isize, picture: bool) -> Option<Event> {
    if msg != SIGNAL {
        return None;
    }
    Some(match (picture, wp) {
        (false, 0) => Event::Ready(lp as usize),
        (false, 1) => Event::Stay(lp as usize),
        (false, 2) => Event::Seen(lp as usize),
        (false, 3) => Event::Tools(lp as usize),
        (true, 4) => Event::GuideDismissed,
        _ => return None,
    })
}
fn signal(h: HWND, op: usize) {
    if let Some(owner) = parent()
        && valid_parent()
    {
        unsafe {
            PostMessageW(owner as HWND, SIGNAL, op, h as isize);
        }
    }
}
pub fn ready(h: HWND) {
    signal(h, 0)
}
pub fn stay(h: HWND) {
    signal(h, 1)
}
pub fn seen(h: HWND) {
    signal(h, 2)
}
pub fn tools(h: HWND) {
    signal(h, 3)
}
pub fn dismiss(h: HWND) {
    unsafe {
        PostMessageW(h, SIGNAL, 4, 0);
    }
}
pub fn close(h: HWND) {
    unsafe {
        PostMessageW(h, WM_CLOSE, 0, 0);
    }
}
pub fn restore(h: HWND) {
    unsafe {
        PostMessageW(h, REOPEN, 0, 0);
    }
}
