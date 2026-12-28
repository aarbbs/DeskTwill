//! A separate, hollow topmost HWND. Both edges are inside the requested pixels,
//! even along a monitor edge. Neither the capture rect nor its aspect ratio changes.
use crate::geometry::Rect;
use anyhow::{Result, ensure};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{Dwm::*, Gdi::*},
        UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

pub const STYLES: u32 =
    WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT;
pub struct Border(HWND);

impl Drop for Border {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
fn inset(r: Rect, d: i32) -> Rect {
    Rect::new(r.x + d, r.y + d, r.right - d, r.bottom - d)
}
pub(crate) fn edges(r: Rect, scale: f32, paused: bool) -> [(Rect, i32, u32); 2] {
    let width = (scale * 2.).round().clamp(2., 5.) as i32;
    [
        (r, 1, 0x10232c),
        (inset(r, 1), width, if paused { 0xffbc42 } else { 0x2af2cb }),
    ]
}
fn paint(h: HWND, scale: f32, paused: bool) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(h, &mut paint);
        let mut rc = RECT::default();
        GetClientRect(h, &mut rc);
        for (r, width, rgb) in edges(Rect::new(0, 0, rc.right, rc.bottom), scale, paused) {
            let brush = CreateSolidBrush(rgb.swap_bytes() >> 8);
            for n in 0..width {
                let f = inset(r, n);
                FrameRect(
                    dc,
                    &RECT {
                        left: f.x,
                        top: f.y,
                        right: f.right,
                        bottom: f.bottom,
                    },
                    brush,
                );
            }
            DeleteObject(brush);
        }
        EndPaint(h, &paint);
    }
}
unsafe extern "system" fn proc(
    h: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    data: usize,
) -> isize {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(h, f32::from_bits(data as u32), data >> 32 != 0);
            0
        }
        _ => unsafe { DefSubclassProc(h, msg, wp, lp) },
    }
}
impl Border {
    pub fn show(area: Rect, scale: f32, video: bool) -> Result<Self> {
        unsafe {
            let (width, height) = (area.width(), area.height());
            ensure!(
                width >= 16 && height >= 16 && width <= 16384 && height <= 16384,
                "采集区域尺寸不合适"
            );
            ensure!(
                !video || (width <= 4096 && height <= 4096),
                "录屏每边需要 16 至 4096 像素"
            );
            let h = CreateWindowExW(
                STYLES,
                w!("STATIC"),
                if video {
                    w!("DeskTwill · 录制边界")
                } else {
                    w!("DeskTwill · 长图边界")
                },
                WS_POPUP,
                area.x,
                area.y,
                width,
                height,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            ensure!(!h.is_null(), "无法创建采集边界");
            let b = Self(h);
            let pref = DWMWCP_DONOTROUND;
            DwmSetWindowAttribute(
                h,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const pref).cast(),
                4,
            );
            ensure!(
                SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA) != 0,
                "无法设置边界穿透"
            );
            let mut actual = WDA_NONE;
            ensure!(
                SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE) != 0
                    && GetWindowDisplayAffinity(h, &mut actual) != 0
                    && actual == WDA_EXCLUDEFROMCAPTURE,
                "无法从画面中排除采集边界，请使用支持此功能的 Windows"
            );
            let d = edges(area, scale, false)[1].1 + 1;
            let outer = CreateRectRgn(0, 0, width, height);
            let inner = CreateRectRgn(d, d, width - d, height - d);
            let ok = !outer.is_null()
                && !inner.is_null()
                && CombineRgn(outer, outer, inner, RGN_DIFF) != 0;
            DeleteObject(inner);
            if !ok || SetWindowRgn(h, outer, 0) == 0 {
                DeleteObject(outer);
                anyhow::bail!("创建采集边界失败");
            }
            b.update(scale, false)?;
            ensure!(
                SetWindowPos(
                    h,
                    HWND_TOPMOST,
                    area.x,
                    area.y,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW
                ) != 0
                    && crate::native::aligned(h, area)
                    && DwmFlush() >= 0,
                "采集边界无法对齐，已取消采集"
            );
            Ok(b)
        }
    }
    pub fn update(&self, scale: f32, paused: bool) -> Result<()> {
        unsafe {
            ensure!(
                SetWindowSubclass(
                    self.0,
                    Some(proc),
                    321,
                    scale.to_bits() as usize | (paused as usize) << 32
                ) != 0,
                "无法更新边界"
            );
            InvalidateRect(self.0, null(), 0);
            UpdateWindow(self.0);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edge_geometry() {
        for scale in [1., 1.25, 1.5, 2.] {
            for r in [
                Rect::new(-2560, -400, 0, 1040),
                Rect::new(0, 0, 1920, 1080),
                Rect::new(-8, -8, 8, 8),
            ] {
                let e = edges(r, scale, false);
                assert_eq!(e[0].0, r);
                assert!(inset(e[1].0, e[1].1).valid());
                assert_ne!(e[1].2, edges(r, scale, true)[1].2);
            }
        }
    }
    #[test]
    #[ignore = "displays a full-screen test border"]
    fn native_hollow_no_activate_and_cleanup() {
        crate::native::init();
        for (area, scale) in [
            (Rect::new(0, 0, 300, 160), 1.),
            (Rect::new(-90, -55, 210, 105), 1.25),
            (Rect::new(0, 0, 300, 160), 1.5),
            (
                Rect::new(0, 0, unsafe { GetSystemMetrics(SM_CXSCREEN) }, unsafe {
                    GetSystemMetrics(SM_CYSCREEN)
                }),
                2.,
            ),
        ] {
            let b = Border::show(area, scale, true).unwrap();
            let h = b.0;
            unsafe {
                assert_eq!(GetWindowLongW(h, GWL_EXSTYLE) as u32 & STYLES, STYLES);
                assert_eq!(SendMessageW(h, WM_NCHITTEST, 0, 0), HTTRANSPARENT as isize);
                assert_ne!(GetForegroundWindow(), h);
                let reg = CreateRectRgn(0, 0, 0, 0);
                assert_ne!(GetWindowRgn(h, reg), 0);
                assert_eq!(PtInRegion(reg, 45, 30), 0);
                assert_ne!(PtInRegion(reg, 0, 0), 0);
                DeleteObject(reg);
                assert!(crate::capture::is_protected(h));
                b.update(scale, true).unwrap();
                drop(b);
                assert_eq!(IsWindow(h), 0);
            }
        }
    }
}
