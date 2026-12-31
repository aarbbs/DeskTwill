use crate::geometry::Rect;
use anyhow::{Result, ensure};
use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::{
        Dwm::*,
        Gdi::{
            ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO,
            MonitorFromWindow,
        },
    },
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::{
            MOD_NOREPEAT, RegisterHotKey, SetFocus, UnregisterHotKey, VK_ESCAPE,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub fn init() {
    unsafe {
        // The manifest may already have chosen per-monitor awareness.
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn primary_workspace() -> Option<(Rect, u32)> {
    let mut r = RECT::default();
    unsafe {
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut r).cast(), 0) == 0 {
            return None;
        }
        Some((
            Rect::new(r.left, r.top, r.right, r.bottom),
            GetDpiForSystem().max(96),
        ))
    }
}

// Use physical pixels in the primary work area, including taskbars docked
// along the top or left. Leave the central fifth of the screen clear.
fn test_corner(work: Rect, width: i32, height: i32) -> Result<Rect> {
    let x = work.x + 8;
    let y = work.y + 8;
    let max_width = work.width() * 2 / 5 - 8;
    let max_height = work.height() * 2 / 5 - 8;
    ensure!(
        max_width >= 320 && max_height >= 180,
        "测试窗口无法避开屏幕中心"
    );
    let scale = 1f64
        .min(f64::from(max_width) / f64::from(width))
        .min(f64::from(max_height) / f64::from(height));
    Ok(Rect::new(
        x,
        y,
        x + (f64::from(width) * scale) as i32,
        y + (f64::from(height) * scale) as i32,
    ))
}

/// Both checks start hidden. Only show our own window after verifying the
/// actual outer bounds, since Windows can adjust a requested size for DPI.
pub fn show_test_window(h: HWND, width: i32, height: i32) -> Result<Rect> {
    unsafe {
        let mut pid = 0;
        ensure!(
            GetWindowThreadProcessId(h, &mut pid) != 0
                && pid == std::process::id()
                && IsWindowVisible(h) == 0,
            "测试窗口必须由当前进程创建且尚未显示"
        );
        let mut bounds = RECT::default();
        ensure!(
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut bounds).cast(), 0) != 0,
            "无法确定工作区"
        );
        let area = test_corner(
            Rect::new(bounds.left, bounds.top, bounds.right, bounds.bottom),
            width,
            height,
        )?;
        let style = (GetWindowLongW(h, GWL_EXSTYLE) as u32 & !WS_EX_APPWINDOW)
            | WS_EX_NOACTIVATE
            | WS_EX_TOOLWINDOW;
        SetWindowLongW(h, GWL_EXSTYLE, style as i32);
        windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(h, 0);
        dwm_option(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
        ensure!(
            SetWindowPos(
                h,
                HWND_TOP,
                area.x,
                area.y,
                area.width(),
                area.height(),
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED
            ) != 0
                && GetWindowRect(h, &mut bounds) != 0
                && Rect::new(bounds.left, bounds.top, bounds.right, bounds.bottom) == area
                && GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0,
            "无法在左上角定位测试窗口"
        );
        ensure!(
            SetWindowPos(
                h,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW
            ) != 0
                && IsWindowVisible(h) != 0
                && GetForegroundWindow() != h,
            "无法无焦点显示测试窗口"
        );
        Ok(area)
    }
}

#[cfg(test)]
#[test]
fn corner_checks_leave_the_center_free_and_keep_the_card_at_native_size() {
    for work in [
        Rect::new(0, 0, 3840, 2100),
        Rect::new(70, 42, 1366, 768),
        Rect::new(0, 0, 1024, 600),
    ] {
        for (width, height) in [(880, 580), (320, 180)] {
            let placed = test_corner(work, width, height).unwrap();
            assert_eq!((placed.x, placed.y), (work.x + 8, work.y + 8));
            assert!(placed.right <= work.x + work.width() * 2 / 5);
            assert!(placed.bottom <= work.y + work.height() * 2 / 5);
            if width == 320 {
                assert_eq!((placed.width(), placed.height()), (320, 180));
            }
        }
    }
    assert!(test_corner(Rect::new(0, 0, 640, 480), 320, 180).is_err());
}

pub fn hwnd(window: &Window) -> HWND {
    match HasWindowHandle::window_handle(window)
        .expect("Windows HWND")
        .as_raw()
    {
        RawWindowHandle::Win32(h) => h.hwnd.get() as HWND,
        _ => unreachable!(),
    }
}

// GPUI's Windows zoom_window always maximizes, even on a second click.
pub fn toggle_maximize(window: &Window) {
    let command = if window.is_maximized() {
        SW_RESTORE
    } else {
        SW_MAXIMIZE
    };
    unsafe { ShowWindowAsync(hwnd(window), command) };
}

fn dwm_option(h: HWND, attribute: i32, value: i32) {
    unsafe {
        DwmSetWindowAttribute(h, attribute as u32, (&raw const value).cast(), 4);
    }
}

/// Restores the launcher's previous state even when capture or opening the overlay fails.
pub struct Hidden(Option<(HWND, bool)>);
impl Hidden {
    /// The hidden window is about to close. Restoring it would flash the frozen desktop.
    pub fn keep_hidden(mut self) {
        self.0 = None;
    }

    pub fn hide(h: HWND) -> Result<Self> {
        unsafe {
            if IsIconic(h) != 0 || IsWindowVisible(h) == 0 {
                return Ok(Self(None));
            }
            let was_active = GetForegroundWindow() == h;
            dwm_option(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
            ShowWindow(h, SW_HIDE);
            let guard = Self(Some((h, was_active)));
            ensure!(
                IsWindowVisible(h) == 0 && DwmFlush() >= 0,
                "无法隐藏截图窗口，请重试"
            );
            Ok(guard)
        }
    }
}
impl Drop for Hidden {
    fn drop(&mut self) {
        if let Some((h, active)) = self.0 {
            unsafe {
                if IsWindow(h) != 0 {
                    ShowWindow(h, if active { SW_SHOW } else { SW_SHOWNOACTIVATE });
                    dwm_option(h, DWMWA_TRANSITIONS_FORCEDISABLED, 0);
                }
            }
        }
    }
}

pub fn show_overlay(h: HWND, area: Rect) -> Result<()> {
    dwm_option(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
    dwm_option(h, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND);
    unsafe {
        SetWindowLongW(h, GWL_STYLE, WS_POPUP as i32);
        // A WM_DPICHANGED handler may have applied its suggested rectangle during the first move.
        for _ in 0..2 {
            ensure!(
                SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    area.x,
                    area.y,
                    area.width(),
                    area.height(),
                    SWP_NOACTIVATE | SWP_FRAMECHANGED
                ) != 0,
                "无法定位截图窗口"
            );
            if aligned(h, area) {
                break;
            }
        }
        ensure!(aligned(h, area), "桌面范围已变化，请重试");
        ShowWindow(h, SW_SHOW);
        SetForegroundWindow(h);
        SetFocus(h);
        // Windows can withhold foreground activation. Only bridge Esc while waiting
        // for the first real click. Never redirect Enter or text from other apps.
        install_escape(h, false);
    }
    Ok(())
}

pub const ESC_ID: usize = 0x1b01;

/// Keep the countdown out of the focus chain so menus can stay open.
pub fn show_countdown(h: HWND, owner: HWND) -> Result<bool> {
    unsafe {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let screen = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        ensure!(
            GetMonitorInfoW(screen, &mut monitor) != 0,
            "无法定位倒计时窗口"
        );
        dwm_option(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
        SetWindowLongW(h, GWL_STYLE, WS_POPUP as i32);
        let style = (GetWindowLongW(h, GWL_EXSTYLE) as u32 & !WS_EX_APPWINDOW)
            | WS_EX_NOACTIVATE
            | WS_EX_TOOLWINDOW;
        SetWindowLongW(h, GWL_EXSTYLE, style as i32);
        for _ in 0..2 {
            let dpi = GetDpiForWindow(h) as i32;
            ensure!(
                SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    monitor.rcWork.left + 12 * dpi / 96,
                    monitor.rcWork.top + 12 * dpi / 96,
                    246 * dpi / 96,
                    52 * dpi / 96,
                    SWP_NOACTIVATE | SWP_FRAMECHANGED
                ) != 0,
                "无法显示倒计时窗口"
            );
        }
        ShowWindow(h, SW_SHOWNOACTIVATE);
        ensure!(IsWindowVisible(h) != 0, "无法显示倒计时窗口");
    }
    Ok(install_escape(h, true))
}

fn install_escape(h: HWND, live: bool) -> bool {
    unsafe {
        if (!live && GetForegroundWindow() == h)
            || SetWindowSubclass(h, Some(escape_bridge), ESC_ID, live as usize) == 0
        {
            return false;
        }
        if RegisterHotKey(h, ESC_ID as i32, MOD_NOREPEAT, VK_ESCAPE as u32) == 0 {
            RemoveWindowSubclass(h, Some(escape_bridge), ESC_ID);
            return false;
        }
        true
    }
}
pub fn remove_escape(h: HWND) {
    unsafe {
        UnregisterHotKey(h, ESC_ID as i32);
        RemoveWindowSubclass(h, Some(escape_bridge), ESC_ID);
    }
}

// Bind once, after the frozen overlay is hidden. Re-hit-test every step so
// another app that covers the selection can never become the new recipient.
#[cfg(not(test))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ScrollTarget {
    window: usize,
    pid: u32,
    thread: u32,
}

#[cfg(not(test))]
impl ScrollTarget {
    pub fn at(area: Rect) -> Option<Self> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
        let (x, y) = scroll_point(area);
        unsafe {
            let h = WindowFromPoint(POINT { x, y });
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(h, &mut pid);
            if thread == 0
                || pid == std::process::id()
                || IsWindowEnabled(h) == 0
                || IsWindowVisible(h) == 0
                || h == GetDesktopWindow()
            {
                return None;
            }
            Some(Self {
                window: h as usize,
                pid,
                thread,
            })
        }
    }

    pub fn advance(self, area: Rect) -> bool {
        Self::at(area) == Some(self) && post_wheel(self.window as HWND, area)
    }
}

fn scroll_point(area: Rect) -> (i32, i32) {
    (area.x + area.width() / 2, area.y + area.height() / 2)
}

fn post_wheel(h: HWND, area: Rect) -> bool {
    let (x, y) = scroll_point(area);
    let (Ok(x), Ok(y)) = (i16::try_from(x), i16::try_from(y)) else {
        return false;
    };
    let point = (x as u16 as u32) | ((y as u16 as u32) << 16);
    // High-resolution deltas give short selections more intermediate frames
    // in apps that support them. Other controls accumulate up to one notch.
    let delta = if area.height() < 240 {
        WHEEL_DELTA / 2
    } else {
        WHEEL_DELTA
    };
    let wheel = (-(delta as i16) as u16 as usize) << 16;
    unsafe { PostMessageW(h, WM_MOUSEWHEEL, wheel, point as isize) != 0 }
}

#[cfg(test)]
#[test]
fn wheel_uses_signed_screen_coordinates_and_scrolls_our_native_list() {
    unsafe {
        let h = CreateWindowExW(
            0,
            windows_sys::core::w!("LISTBOX"),
            std::ptr::null(),
            WS_POPUP | WS_VSCROLL,
            0,
            0,
            200,
            200,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        assert!(!h.is_null());
        for i in 0..100 {
            let line = windows_sys::core::w!("DeskTwill");
            assert_eq!(SendMessageW(h, LB_ADDSTRING, 0, line as isize), i);
        }
        assert_eq!(SendMessageW(h, LB_GETTOPINDEX, 0, 0), 0);
        for (area, delta) in [
            (Rect::new(-500, -300, -100, 100), -120),
            (Rect::new(0, 0, 100, 130), -60),
        ] {
            assert!(post_wheel(h, area));
            let mut msg = MSG::default();
            assert_ne!(
                PeekMessageW(&mut msg, h, WM_MOUSEWHEEL, WM_MOUSEWHEEL, PM_REMOVE),
                0
            );
            assert_eq!(msg.hwnd, h);
            assert_eq!((msg.wParam >> 16) as i16, delta);
            assert_eq!(msg.wParam & 0xffff, 0);
            assert_eq!(
                (msg.lParam as i16 as i32, (msg.lParam >> 16) as i16 as i32),
                scroll_point(area)
            );
            DispatchMessageW(&msg);
        }
        let top = SendMessageW(h, LB_GETTOPINDEX, 0, 0);
        DestroyWindow(h);
        assert!(top > 0, "native list must advance after a wheel notch");
    }
}

pub fn live_controls(h: HWND, monitor: Rect, area: Rect, video: bool) -> Result<()> {
    dwm_option(h, DWMWA_TRANSITIONS_FORCEDISABLED, 1);
    unsafe {
        SetWindowLongW(h, GWL_STYLE, WS_POPUP as i32);
        SetWindowLongW(
            h,
            GWL_EXSTYLE,
            GetWindowLongW(h, GWL_EXSTYLE) | WS_EX_NOACTIVATE as i32 | WS_EX_TOOLWINDOW as i32,
        );
        // The panel must be omitted, even for a full-monitor recording.
        ensure!(
            SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE) != 0,
            "系统不支持排除控制窗，已取消采集"
        );
        let mut effective = WDA_NONE;
        ensure!(
            GetWindowDisplayAffinity(h, &mut effective) == 0 || effective == WDA_EXCLUDEFROMCAPTURE,
            "此版本 Windows 无法排除控制窗，已取消采集"
        );
        for _ in 0..2 {
            let dpi = GetDpiForWindow(h) as i32;
            let width = if video { 416 } else { 320 } * dpi / 96;
            let height = if video { 92 } else { 188 } * dpi / 96;
            let gap = 12 * dpi / 96;
            let x = if area.y - height - gap * 2 >= monitor.y
                || area.bottom + height + gap * 2 <= monitor.bottom
            {
                (area.right - width).clamp(monitor.x, (monitor.right - width).max(monitor.x))
            } else if area.right + width + gap * 2 <= monitor.right {
                area.right + gap
            } else if area.x - width - gap * 2 >= monitor.x {
                area.x - gap - width
            } else {
                monitor.right - width - gap
            };
            let y = if area.y - height - gap * 2 >= monitor.y {
                area.y - height - gap
            } else if area.bottom + height + gap * 2 <= monitor.bottom {
                area.bottom + gap
            } else {
                monitor.y + gap
            };
            ensure!(
                SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    x.max(monitor.x),
                    y,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_FRAMECHANGED
                ) != 0,
                "无法定位控制窗"
            );
        }
        ShowWindow(h, SW_SHOWNOACTIVATE);
        ensure!(DwmFlush() >= 0, "无法同步控制窗");
    }
    install_escape(h, true);
    Ok(())
}
unsafe extern "system" fn escape_bridge(
    h: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    live: usize,
) -> isize {
    unsafe {
        if msg == WM_HOTKEY && wp == id {
            PostMessageW(h, WM_KEYDOWN, VK_ESCAPE as usize, 1);
            PostMessageW(h, WM_KEYUP, VK_ESCAPE as usize, 0xc0000001);
            return 0;
        }
        if msg == WM_NCDESTROY
            || (msg == WM_ENABLE && wp == 0)
            || (live == 0 && msg == WM_ACTIVATE && wp & 0xffff != WA_INACTIVE as usize)
            || (live == 0 && msg == WM_SETFOCUS && GetForegroundWindow() == h)
        {
            UnregisterHotKey(h, id as i32);
            RemoveWindowSubclass(h, Some(escape_bridge), id);
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}

pub fn aligned(h: HWND, area: Rect) -> bool {
    unsafe {
        let mut client = RECT::default();
        let mut p = POINT::default();
        GetClientRect(h, &mut client) != 0
            && ClientToScreen(h, &mut p) != 0
            && Rect::new(p.x, p.y, p.x + client.right, p.y + client.bottom) == area
    }
}

pub fn error(text: &str) {
    let message: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            windows_sys::core::w!("DeskTwill"),
            MB_ICONERROR,
        );
    }
}
