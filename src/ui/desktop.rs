//! Native integration stays on the launcher's UI thread. No shell or registry
//! interaction from isolated desktops, including packaged launch checks.
use anyhow::{Result, ensure};
pub(super) mod pictures;
use std::ptr::{null, null_mut};
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{
        DataExchange::COPYDATASTRUCT,
        LibraryLoader::GetModuleHandleW,
        RemoteDesktop::{
            NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
            WTSUnRegisterSessionNotification,
        },
        StationsAndDesktops::*,
        Threading::GetCurrentThreadId,
    },
    UI::{Shell::*, WindowsAndMessaging::*},
};
use winreg::{RegKey, enums::*};

pub fn foreground_check() -> bool {
    static CHECK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CHECK.get_or_init(|| !cfg!(test) && std::env::args_os().any(|arg| arg == "--test-launch"))
}

pub fn isolated() -> bool {
    cfg!(test) || foreground_check() || test_desktop().unwrap_or(true)
}

pub(super) fn test_desktop() -> Option<bool> {
    unsafe {
        let mut buf = [0u16; 256];
        let mut needed = 0;
        if GetUserObjectInformationW(
            GetThreadDesktop(GetCurrentThreadId()),
            UOI_NAME,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut needed,
        ) == 0
        {
            return None;
        }
        Some(String::from_utf16_lossy(&buf).starts_with("DeskTwill-Test-"))
    }
}
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
fn login_command() -> Result<String> {
    let exe = std::env::current_exe()?;
    Ok(format!(
        "\"{}\" --startup",
        exe.to_str()
            .ok_or_else(|| anyhow::anyhow!("应用路径无效"))?
    ))
}
pub fn login() -> bool {
    if isolated() {
        return false;
    }
    let value = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN)
        .and_then(|k| k.get_value::<String, _>("DeskTwill"));
    value.is_ok_and(|v| login_command().is_ok_and(|ours| ours.eq_ignore_ascii_case(&v)))
}
pub fn set_login(enable: bool) -> Result<()> {
    ensure!(!isolated(), "测试桌面禁止更改登录项");
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
    if enable {
        key.set_value("DeskTwill", &login_command()?)?;
    } else if login() {
        key.delete_value("DeskTwill")?;
    }
    ensure!(login() == enable, "登录设置未生效");
    Ok(())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}
const EVENT: u32 = WM_APP + 0x51a;
const REOPEN: u32 = EVENT + 2;
const PROP: &str = "DeskTwill.Main.C038A64A";
const SUB: usize = 0x4454;
pub enum Action {
    Picture(pictures::Event),
    Image(PathBuf),
    HidePrivate,
    Show,
    RememberPlacement,
    Notes,
    History,
    Settings,
    Update,
    Quit,
}
const IMAGE_REQUEST: usize = 0x4454494d;

pub(super) fn send_image(h: HWND, path: &Path) -> bool {
    let mut data: Vec<u16> = path.as_os_str().encode_wide().collect();
    let packet = COPYDATASTRUCT {
        dwData: IMAGE_REQUEST,
        cbData: (data.len() * 2) as u32,
        lpData: data.as_mut_ptr().cast(),
    };
    let mut response = 0;
    unsafe {
        SendMessageTimeoutW(
            h,
            WM_COPYDATA,
            0,
            (&raw const packet) as isize,
            SMTO_ABORTIFHUNG,
            3000,
            &mut response,
        ) != 0
            && response == 1
    }
}

fn image_request(data: &[u16]) -> Option<PathBuf> {
    let path = PathBuf::from(OsString::from_wide(data));
    (path.is_absolute() && super::associations::IMAGES.accepts(&path)).then_some(path)
}

pub fn existing(startup: bool, image: Option<&Path>) -> bool {
    unsafe extern "system" fn visit(h: HWND, l: LPARAM) -> i32 {
        unsafe {
            if !GetPropW(h, wide(PROP).as_ptr()).is_null() {
                *(l as *mut HWND) = h;
                return 0;
            }
        }
        1
    }
    if isolated() {
        return false;
    }
    unsafe {
        let mut found: HWND = null_mut();
        EnumWindows(Some(visit), (&raw mut found) as isize);
        if found.is_null() {
            return false;
        }
        if let Some(path) = image {
            if !send_image(found, path) {
                crate::native::error("DeskTwill 未能接收图片，请在主窗口中重新打开。");
            }
            return true;
        }
        startup || PostMessageW(found, REOPEN, 0, 0) != 0
    }
}
fn notify(h: HWND, action: u32) -> bool {
    unsafe {
        let mut info = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: h,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: EVENT,
            hIcon: LoadIconW(GetModuleHandleW(null()), 1usize as _),
            ..Default::default()
        };
        for (dst, src) in info.szTip.iter_mut().zip("DeskTwill".encode_utf16()) {
            *dst = src;
        }
        Shell_NotifyIconW(action, &info) != 0
    }
}
fn show(h: HWND) {
    unsafe {
        ShowWindow(
            h,
            if IsIconic(h) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        SetForegroundWindow(h);
    }
}
fn menu(h: HWND, (notes, history): (bool, bool)) -> Option<Action> {
    unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return None;
        }
        for (i, name) in ["打开 DeskTwill", "便签", "剪贴板历史", "设置", "退出程序"]
            .iter()
            .enumerate()
        {
            if (i == 1 && !notes) || (i == 2 && !history) {
                continue;
            }
            if i == 4 {
                AppendMenuW(m, MF_SEPARATOR, 0, null());
            }
            AppendMenuW(m, MF_STRING, i + 1, wide(name).as_ptr());
        }
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        SetForegroundWindow(h);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, h, null());
        DestroyMenu(m);
        PostMessageW(h, WM_NULL, 0, 0);
        match id {
            1 => Some(Action::Show),
            2 => Some(Action::Notes),
            3 => Some(Action::History),
            4 => Some(Action::Settings),
            5 => Some(Action::Quit),
            _ => None,
        }
    }
}
struct Hook {
    session: std::cell::Cell<bool>,
    plugins: std::cell::Cell<(bool, bool)>,
    maximized: std::cell::Cell<bool>,
    tx: async_channel::Sender<Action>,
    taskbar: u32,
    installed: std::cell::Cell<bool>,
    picture: bool,
}
impl Hook {
    fn ensure_icon(&self, h: HWND) -> bool {
        let actions = if self.installed.get() {
            [NIM_MODIFY, NIM_ADD]
        } else {
            [NIM_ADD, NIM_MODIFY]
        };
        let ok = actions.into_iter().any(|action| notify(h, action));
        self.installed.set(ok);
        ok
    }
}
pub struct Tray {
    h: HWND,
    hook: Box<Hook>,
    attached: bool,
    first_show: bool,
}
impl Tray {
    pub fn new(h: HWND) -> (Self, async_channel::Receiver<Action>) {
        let (tx, rx) = async_channel::unbounded();
        let hook = Box::new(Hook {
            session: false.into(),
            plugins: Default::default(),
            maximized: unsafe { IsZoomed(h) != 0 }.into(),
            tx,
            taskbar: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
            installed: false.into(),
            picture: pictures::active(),
        });
        let attached =
            unsafe { SetWindowSubclass(h, Some(proc), SUB, (&*hook as *const Hook) as usize) != 0 };
        if attached {
            pictures::mark(h, hook.picture);
        }
        if attached && !isolated() && !hook.picture {
            unsafe {
                hook.session
                    .set(WTSRegisterSessionNotification(h, NOTIFY_FOR_THIS_SESSION) != 0);
                SetPropW(h, wide(PROP).as_ptr(), h);
            }
        }
        (
            Self {
                h,
                hook,
                attached,
                first_show: super::startup(),
            },
            rx,
        )
    }
    pub fn handle(&self) -> HWND {
        self.h
    }
    pub fn set_plugins(&self, notes: bool, history: bool) {
        self.hook.plugins.set((notes, history));
    }
    pub fn restore(&mut self, window: &gpui::Window) {
        if std::mem::take(&mut self.first_show) {
            // GPUI defers the initial placement of a hidden login window until
            // its first activation. A raw ShowWindow would bypass it.
            window.activate_window();
        } else {
            show(self.h)
        }
    }
    pub fn maximized_if_visible(&self) -> Option<bool> {
        // Minimize and temporary capture/tray hides are not new placements.
        unsafe {
            (IsWindowVisible(self.h) != 0).then(|| {
                if IsIconic(self.h) != 0 {
                    self.hook.maximized.get()
                } else {
                    IsZoomed(self.h) != 0
                }
            })
        }
    }
    pub fn install(&self) -> bool {
        #[cfg(test)]
        super::smoke::TRAY_REQUESTED.store(true, std::sync::atomic::Ordering::SeqCst);
        self.attached && !self.hook.picture && !isolated() && self.hook.ensure_icon(self.h)
    }
    pub fn announce(&self, version: &semver::Version) -> bool {
        if isolated() || unsafe { GetForegroundWindow() == self.h } || !self.install() {
            return false;
        }
        let mut info = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.h,
            uID: 1,
            uFlags: NIF_INFO,
            dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME,
            ..Default::default()
        };
        let title = format!("DeskTwill {version} 可用");
        for (dest, src) in info
            .szInfoTitle
            .iter_mut()
            .take(63)
            .zip(title.encode_utf16())
        {
            *dest = src;
        }
        for (dest, src) in info
            .szInfo
            .iter_mut()
            .zip("点击查看更新内容。安装前需要手动确认。".encode_utf16())
        {
            *dest = src;
        }
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &info) != 0 }
    }
    pub fn hide(&self) -> bool {
        if !self.install() {
            return false;
        }
        unsafe {
            ShowWindow(self.h, SW_HIDE);
            IsWindowVisible(self.h) == 0
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            if self.hook.installed.replace(false) {
                notify(self.h, NIM_DELETE);
            }
            if self.attached && IsWindow(self.h) != 0 {
                if self.hook.session.replace(false) {
                    WTSUnRegisterSessionNotification(self.h);
                }
                pictures::unmark(self.h);
                RemovePropW(self.h, wide(PROP).as_ptr());
                RemoveWindowSubclass(self.h, Some(proc), SUB);
            }
        }
    }
}
unsafe extern "system" fn proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        // SetWindowSubclass and Drop run on this same thread. Do not hold the
        // reference across TrackPopupMenu, which may process nested messages.
        let hook = &*(data as *const Hook);
        if let Some(event) = pictures::event(msg, wp, lp, hook.picture) {
            return hook.tx.try_send(Action::Picture(event)).is_ok() as isize;
        }
        if msg == WM_COPYDATA && lp != 0 {
            // Windows owns this buffer only during the synchronous callback.
            let packet = &*(lp as *const COPYDATASTRUCT);
            if packet.dwData == IMAGE_REQUEST {
                if packet.lpData.is_null()
                    || !packet.lpData.cast::<u16>().is_aligned()
                    || !(2..=65534).contains(&packet.cbData)
                    || !packet.cbData.is_multiple_of(2)
                {
                    return 0;
                }
                let units = std::slice::from_raw_parts(
                    packet.lpData.cast::<u16>(),
                    packet.cbData as usize / 2,
                );
                return image_request(units)
                    .is_some_and(|path| hook.tx.try_send(Action::Image(path)).is_ok())
                    as isize;
            }
        }
        if msg == WM_WTSSESSION_CHANGE
            || msg == WM_POWERBROADCAST
                && matches!(
                    wp as u32,
                    PBT_APMSUSPEND | PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND
                )
        {
            let _ = hook.tx.try_send(Action::HidePrivate);
        }
        // Only queue a save after a drag or a change of maximize state, never
        // once per WM_MOVE / WM_SIZE while dragging a resize handle.
        let state_changed = match (msg, wp as u32) {
            (WM_SIZE, SIZE_MAXIMIZED) => !hook.maximized.replace(true),
            (WM_SIZE, SIZE_RESTORED) => hook.maximized.replace(false),
            _ => false,
        };
        if msg == WM_EXITSIZEMOVE || state_changed {
            let _ = hook.tx.try_send(Action::RememberPlacement);
        }
        if msg == EVENT || msg == REOPEN {
            let tx = hook.tx.clone();
            let cmd = if msg == REOPEN {
                Some(Action::Show)
            } else {
                match lp as u32 {
                    WM_LBUTTONUP => Some(Action::Show),
                    NIN_BALLOONUSERCLICK => Some(Action::Update),
                    WM_RBUTTONUP => menu(h, hook.plugins.get()),
                    _ => None,
                }
            };
            if let Some(cmd) = cmd {
                let _ = tx.try_send(cmd);
            }
            return 0;
        }
        if msg != 0 && msg == hook.taskbar && !hook.picture && !isolated() {
            hook.installed.set(false);
            if !hook.ensure_icon(h) && IsWindowVisible(h) == 0 {
                ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
        if msg == WM_NCDESTROY {
            if hook.session.replace(false) {
                WTSUnRegisterSessionNotification(h);
            }
            if hook.installed.replace(false) {
                notify(h, NIM_DELETE);
            }
            pictures::unmark(h);
            RemovePropW(h, wide(PROP).as_ptr());
            RemoveWindowSubclass(h, Some(proc), SUB);
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}
