//! Small click-through patches. Exclusion is mandatory before any patch can show.
use super::Layer;
use crate::geometry::Rect;
use anyhow::{Result, ensure};
use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT, SIZE},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

struct Patch(HWND);
impl Drop for Patch {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
impl Patch {
    fn new() -> Result<Self> {
        unsafe {
            let h = CreateWindowExW(
                crate::border::STYLES,
                w!("STATIC"),
                w!("DeskTwill · 演示反馈"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            ensure!(!h.is_null(), "演示浮层创建失败");
            let p = Self(h);
            let mut flag = WDA_NONE;
            ensure!(
                SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE) != 0
                    && GetWindowDisplayAffinity(h, &mut flag) != 0
                    && flag == WDA_EXCLUDEFROMCAPTURE,
                "系统无法排除演示浮层"
            );
            Ok(p)
        }
    }
    fn show(&self, area: Rect, l: &Layer) -> Result<()> {
        let r = l.rect;
        let size = SIZE {
            cx: r.width(),
            cy: r.height(),
        };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            ensure!(!dc.is_null(), "演示设备不可用");
            let mut ptr = null_mut();
            let image = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
            let mut ok = false;
            if !image.is_null() && !ptr.is_null() {
                ptr.cast::<u8>()
                    .copy_from_nonoverlapping(l.bitmap.bytes.as_ptr(), l.bitmap.bytes.len());
                let old = SelectObject(dc, image);
                let pos = POINT {
                    x: area.x + r.x,
                    y: area.y + r.y,
                };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                ok = !old.is_null()
                    && UpdateLayeredWindow(
                        self.0,
                        null_mut(),
                        &pos,
                        &size,
                        dc,
                        &POINT::default(),
                        0,
                        &blend,
                        ULW_ALPHA,
                    ) != 0;
                SelectObject(dc, old);
            }
            DeleteObject(image);
            DeleteDC(dc);
            ensure!(ok, "演示浮层绘制失败");
            ShowWindow(self.0, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Hud(Vec<Patch>);
impl Hud {
    pub fn key_window(&self, layers: &[Layer]) -> usize {
        layers
            .iter()
            .position(|l| l.badge)
            .and_then(|i| self.0.get(i))
            .map_or(0, |p| p.0 as usize)
    }
    pub fn clear(&self) {
        for p in &self.0 {
            unsafe {
                ShowWindow(p.0, SW_HIDE);
            }
        }
    }
    pub fn show(&mut self, area: Rect, layers: &[Layer]) -> Result<()> {
        for (i, l) in layers.iter().enumerate() {
            if i >= self.0.len() {
                self.0.push(Patch::new()?)
            }
            self.0[i].show(area, l)?;
        }
        for p in self.0.iter().skip(layers.len()) {
            unsafe {
                ShowWindow(p.0, SW_HIDE);
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "shows a native overlay at fixed test coordinates"]
    fn actual_window_is_excluded_passthrough_and_released() {
        let mut h = Hud::default();
        let mut layer = Layer::empty(Rect::new(15, 16, 55, 45));
        layer.bitmap.bytes.fill(220);
        let area = Rect::new(32, 40, 120, 130);
        h.show(area, &[layer]).unwrap();
        let w = h.0[0].0;
        unsafe {
            assert!(crate::capture::is_protected(w));
            assert_eq!(
                GetWindowLongW(w, GWL_EXSTYLE) as u32 & crate::border::STYLES,
                crate::border::STYLES
            );
            assert!(crate::native::aligned(w, Rect::new(47, 56, 87, 85)));
            assert_ne!(IsWindowVisible(w), 0);
            h.clear();
            assert_eq!(IsWindowVisible(w), 0);
            drop(h);
            assert_eq!(IsWindow(w), 0);
        }
    }
}
