//! Freeze the first valid desktop frame. A black image can be legitimate content.
mod composition;
pub(crate) mod detect;
mod region;
use crate::{
    frame::{Bitmap, Scene, Snapshot, Surface},
    geometry::{Point, Rect},
};
use anyhow::{Result, ensure};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM, RECT},
    Graphics::{Dwm::*, Gdi::*},
    System::Threading::{
        GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    },
    UI::WindowsAndMessaging::*,
};

fn rect(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

#[cfg(test)]
pub fn cursor() -> Point {
    Point::new(320, 220)
}
#[cfg(not(test))]
pub fn cursor() -> Point {
    let mut p = windows_sys::Win32::Foundation::POINT::default();
    unsafe {
        GetCursorPos(&mut p);
    }
    Point::new(p.x, p.y)
}

unsafe extern "system" fn monitor(_: HMONITOR, _: HDC, r: *mut RECT, data: LPARAM) -> i32 {
    unsafe {
        (&mut *(data as *mut Vec<Rect>)).push(rect(*r));
    }
    1
}

#[cfg(test)]
pub fn is_protected(hwnd: HWND) -> bool {
    affinity(hwnd) == Some(true)
}

fn affinity(hwnd: HWND) -> Option<bool> {
    let mut value = WDA_NONE;
    unsafe {
        if GetWindowDisplayAffinity(hwnd, &mut value) == 0 {
            return None;
        }
        match value {
            WDA_MONITOR | WDA_EXCLUDEFROMCAPTURE => Some(true),
            WDA_NONE => Some(false),
            _ => None,
        }
    }
}

#[cfg(test)]
fn surface(hwnd: HWND, desktop: Rect) -> Result<Option<Surface>> {
    inspect_window(hwnd, desktop, &mut Vec::new())
}
fn inspect_window(
    hwnd: HWND,
    desktop: Rect,
    unknown: &mut Vec<(usize, Rect)>,
) -> Result<Option<Surface>> {
    unsafe {
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return Ok(None);
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4) >= 0
            && cloaked != 0
        {
            return Ok(None);
        }
        let state = affinity(hwnd);
        let protected = state == Some(true);
        let mut bounds = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&raw mut bounds).cast(),
            size_of::<RECT>() as u32,
        ) < 0
            && GetWindowRect(hwnd, &mut bounds) == 0
        {
            ensure!(!protected, "无法定位受保护窗口");
            return Ok(None);
        }
        let Some(frame) = desktop.intersection(rect(bounds)) else {
            return Ok(None);
        };
        let Some((area, shape, exact)) = region::visible(hwnd, frame) else {
            return Ok(None);
        };
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let mut solid = ex & WS_EX_LAYERED == 0;
        if !solid {
            let mut alpha = 255;
            let mut flags = 0;
            if GetLayeredWindowAttributes(hwnd, null_mut(), &mut alpha, &mut flags) != 0
                && flags & LWA_ALPHA != 0
            {
                if alpha == 0 {
                    return Ok(None);
                }
                solid = alpha == 255 && flags & LWA_COLORKEY == 0;
            }
        }
        let mut class = [0u16; 80];
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if !protected
            && (ex & WS_EX_TRANSPARENT != 0
                || matches!(
                    String::from_utf16_lossy(&class[..n as usize]).as_str(),
                    "Progman" | "WorkerW" | "tooltips_class32" | "SysShadow"
                ))
        {
            return Ok(None);
        }
        if state.is_none() {
            unknown.push((hwnd as usize, area));
        }
        // A DirectComposition app can cover another window without a redirection
        // bitmap. Keep the stricter rectangular-source rules for WGC separately.
        let opaque = solid && exact && ex & WS_EX_TRANSPARENT == 0;
        let mut pid = 0;
        let source = (state == Some(false)
            && opaque
            && shape.is_empty()
            && ex & WS_EX_NOREDIRECTIONBITMAP == 0
            && area == rect(bounds)
            && GetWindowThreadProcessId(hwnd, &mut pid) != 0)
            .then_some((hwnd as usize, pid));
        Ok(Some(Surface {
            source,
            rect: area,
            shape,
            exclusion: protected.then_some(hwnd as usize),
            opaque,
        }))
    }
}

struct Census {
    desktop: Rect,
    windows: Vec<Surface>,
    unknown: Vec<(usize, Rect)>,
}
unsafe extern "system" fn window(hwnd: HWND, data: LPARAM) -> i32 {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == GetCurrentProcessId() {
            return 1;
        }
    }
    let state = unsafe { &mut *(data as *mut Census) };
    match inspect_window(hwnd, state.desktop, &mut state.unknown) {
        Ok(Some(s)) => state.windows.push(s),
        Ok(None) => {}
        Err(_) => return 0,
    }
    1
}

fn layout() -> Result<Scene> {
    let mut monitors: Vec<Rect> = Vec::new();
    unsafe {
        ensure!(
            EnumDisplayMonitors(
                null_mut(),
                null(),
                Some(monitor),
                (&raw mut monitors) as isize
            ) != 0
                && !monitors.is_empty(),
            "无法读取显示器布局"
        );
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let desktop = Rect::new(
            x,
            y,
            x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        );
        ensure!(
            desktop.valid()
                && monitors
                    .iter()
                    .all(|m| desktop.intersection(*m) == Some(*m)),
            "显示器布局已更改，请重试"
        );
        ensure!(
            desktop.width() <= 16384
                && desktop.height() <= 16384
                && desktop.width() as i64 * desktop.height() as i64 <= 64_000_000,
            "桌面尺寸超过渲染限制"
        );
        let mut data = Census {
            desktop,
            windows: vec![],
            unknown: vec![],
        };
        ensure!(
            EnumWindows(Some(window), (&raw mut data) as isize) != 0,
            "无法读取窗口范围"
        );
        let mut scene = Scene::new(desktop, monitors, data.windows);
        scene.unverified = data.unknown;
        Ok(scene)
    }
}

struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            if !self.bmp.is_null() {
                DeleteObject(self.bmp);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}

/// The source can be a memory DC in tests. GDI must finish before reading DIB memory.
fn transfer(source: HDC, area: Rect, rop: ROP_CODE) -> Result<Bitmap> {
    let (w, h) = (area.width(), area.height());
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits = null_mut();
        let mut dib = Dib {
            dc: CreateCompatibleDC(source),
            bmp: null_mut(),
            old: null_mut(),
        };
        ensure!(!dib.dc.is_null(), "无法创建设备上下文");
        dib.bmp = CreateDIBSection(source, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        ensure!(!dib.bmp.is_null() && !bits.is_null(), "无法分配截图缓冲区");
        dib.old = SelectObject(dib.dc, dib.bmp);
        ensure!(!dib.old.is_null(), "无法绑定截图缓冲区");
        ensure!(
            BitBlt(dib.dc, 0, 0, w, h, source, area.x, area.y, rop) != 0 && GdiFlush() != 0,
            "系统未能捕获桌面"
        );
        let mut bytes =
            std::slice::from_raw_parts(bits.cast::<u8>(), w as usize * h as usize * 4).to_vec();
        for a in bytes.iter_mut().skip(3).step_by(4) {
            *a = 255;
        }
        Ok(Bitmap {
            width: w as u32,
            height: h as u32,
            bytes,
        })
    }
}

fn app_name(hwnd: HWND) -> Option<String> {
    // No window titles (which can contain document or conversation names).
    let mut pid = 0;
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    unsafe {
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 || affinity(hwnd) != Some(true) {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
    }
    let path = String::from_utf16_lossy(&path[..len as usize]);
    let name = std::path::Path::new(&path).file_stem()?.to_str()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

pub fn freeze() -> Result<Snapshot> {
    unsafe {
        DwmFlush();
    }
    let mut snap = freeze_with(
        layout,
        |desktop| unsafe {
            let screen = GetDC(null_mut());
            ensure!(!screen.is_null(), "无法访问当前桌面");
            let result = transfer(screen, desktop, SRCCOPY | CAPTUREBLT);
            ReleaseDC(null_mut(), screen);
            result
        },
        |scene| composition::desktop(scene, scene.desktop),
    )?;
    // Resolve names only once per still preview, never on the recording hot path.
    for mask in &mut snap.scene.protected {
        if !mask.visible.is_empty() {
            mask.app = app_name(mask.hwnd as HWND);
        }
    }
    Ok(snap)
}
fn freeze_with(
    mut inspect: impl FnMut() -> Result<Scene>,
    read: impl FnOnce(Rect) -> Result<Bitmap>,
    fallback: impl FnOnce(&Scene) -> Result<Bitmap>,
) -> Result<Snapshot> {
    let scene = inspect()?;
    let desk = scene.desktop;
    let (mut bitmap, composed) = match read(desk) {
        Ok(b) if b.fits(desk) => (b, vec![]),
        _ => {
            ensure!(
                !scene.covered(desk),
                "桌面受限，请在原应用中临时允许截图后重试"
            );
            let image = fallback(&scene).map_err(|_| {
                anyhow::anyhow!("常规与系统合成截图均失败，请检查显示器或应用权限后重试")
            })?;
            ensure!(image.fits(desk), "画面尺寸已变化，请重新截图");
            (image, vec![desk])
        }
    };
    let after = inspect()?;
    ensure!(
        scene.desktop == after.desktop && scene.monitors == after.monitors,
        "显示器布局已更改，请重试"
    );
    // A protected window may have moved or appeared during the transfer.
    ensure!(
        scene.masks(scene.desktop) == after.masks(scene.desktop),
        "受限窗口正在移动，等待静止后重试"
    );
    bitmap.redact(&scene);
    Ok(Snapshot {
        scene,
        bitmap,
        composed,
    })
}

/// First intersecting surface only. Never substitute pixels from behind another window.
fn source(scene: &Scene, area: Rect) -> Option<(usize, u32, Rect)> {
    let s = scene
        .windows
        .iter()
        .find(|s| s.rect.intersection(area).is_some())?;
    let (hwnd, pid) = s.source?;
    (s.opaque
        && s.exclusion.is_none()
        && s.rect.intersection(area) == Some(area)
        && !scene.blocked(s.rect)
        && !scene.unverified_at(s.rect)
        && scene
            .monitors
            .iter()
            .any(|m| m.intersection(s.rect) == Some(s.rect)))
    .then_some((hwnd, pid, s.rect))
}

pub fn recover(scene: &Scene, area: Rect) -> Result<Bitmap> {
    recover_with(scene, area, layout, |target| {
        if let Some((hwnd, _, bounds)) = target
            && let Ok(image) = composition::window(hwnd, bounds, area)
            && !image.looks_blank(area, area)
        {
            return Ok(image);
        }
        composition::desktop(scene, area)
    })
}

fn recover_with(
    scene: &Scene,
    area: Rect,
    mut inspect: impl FnMut() -> Result<Scene>,
    read: impl FnOnce(Option<(usize, u32, Rect)>) -> Result<Bitmap>,
) -> Result<Bitmap> {
    ensure!(
        scene.desktop.intersection(area) == Some(area) && !scene.blocked(area),
        "选区受限，请在原应用中临时允许截图后重试"
    );
    let target = source(scene, area);
    let mut guard = Guard::with_known(scene.exclusions().collect());
    let mut check = |now: Scene| -> Result<()> {
        ensure!(
            scene.desktop == now.desktop
                && scene.monitors == now.monitors
                && !now.blocked(area)
                && !guard.ambiguous(&now, area)
                && source(&now, area) == target,
            "窗口或权限已变化，请重新截图"
        );
        Ok(())
    };
    check(inspect()?)?;
    let image = read(target)?;
    check(inspect()?)?;
    ensure!(
        image.fits(area) && !image.looks_blank(area, area),
        "合成画面仍为空白"
    );
    Ok(image)
}

/// A desktop failure is a frame outcome, never a reason to drop a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Clear,
    Partial,
    Protected,
    Moving,
    Layout,
    Transfer,
}
impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Clear => "",
            Self::Partial => "P1 · 受限窗口未录入",
            Self::Protected => "P2 · 全区受限，未录入",
            Self::Moving => "P3 · 边界变化，未录入",
            Self::Layout => "D1 · 范围不确定，重试中",
            Self::Transfer => "G1 · 取帧失败，重试中",
        }
    }
}
pub struct Frame {
    pub image: Bitmap,
    pub status: Status,
}
impl Frame {
    pub fn hold(area: Rect, status: Status) -> Self {
        let mut image = Bitmap {
            width: area.width() as u32,
            height: area.height() as u32,
            bytes: vec![0; area.width() as usize * area.height() as usize * 4],
        };
        image.mask(area, &[area]);
        Self { image, status }
    }
}
#[derive(Default)]
pub struct Guard {
    last: Option<Vec<Rect>>,
    known: Vec<usize>,
}
impl Guard {
    pub fn with_known(known: Vec<usize>) -> Self {
        Self { last: None, known }
    }
    fn ambiguous(&mut self, scene: &Scene, area: Rect) -> bool {
        // An unknown result on an ordinary window is not evidence of exclusion.
        // An exclusion that becomes unreadable must never silently become clear.
        self.known
            .retain(|h| scene.unverified.iter().any(|(id, _)| id == h));
        self.known.extend(scene.exclusions());
        scene
            .unverified
            .iter()
            .any(|(id, r)| self.known.contains(id) && r.intersection(area).is_some())
    }
    pub fn grab(
        &mut self,
        area: Rect,
        mut inspect: impl FnMut() -> Result<Scene>,
        read: impl FnOnce() -> Result<Bitmap>,
    ) -> Frame {
        let check = |s: &Scene| {
            s.desktop.intersection(area) == Some(area)
                && s.monitors.iter().any(|m| m.intersection(area).is_some())
        };
        let Ok(before) = inspect() else {
            return Frame::hold(area, Status::Layout);
        };
        if !check(&before) || self.ambiguous(&before, area) {
            return Frame::hold(area, Status::Layout);
        }
        let masks = before.masks(area);
        let moving = self.last.as_ref().is_some_and(|old| *old != masks);
        self.last = Some(masks.clone());
        if before.covered(area) {
            return Frame::hold(area, Status::Protected);
        }
        // Hold for one observation across transitions, including exit. Never repeat an old frame.
        if moving {
            return Frame::hold(area, Status::Moving);
        }
        let Ok(mut image) = read() else {
            return Frame::hold(area, Status::Transfer);
        };
        let Ok(after) = inspect() else {
            return Frame::hold(area, Status::Layout);
        };
        if before.desktop != after.desktop
            || before.monitors != after.monitors
            || self.ambiguous(&after, area)
        {
            return Frame::hold(area, Status::Layout);
        }
        let end = after.masks(area);
        if masks != end {
            self.last = Some(end);
            return Frame::hold(area, Status::Moving);
        }
        image.mask(area, &masks);
        Frame {
            image,
            status: if masks.is_empty() {
                Status::Clear
            } else {
                Status::Partial
            },
        }
    }

    #[cfg(not(test))]
    pub fn desktop(&mut self, area: Rect) -> Frame {
        if unsafe { DwmFlush() } < 0 {
            return Frame::hold(area, Status::Layout);
        }
        self.grab(area, layout, || unsafe {
            let screen = GetDC(null_mut());
            ensure!(!screen.is_null(), "无法访问桌面");
            let data = transfer(screen, area, SRCCOPY | CAPTUREBLT);
            ReleaseDC(null_mut(), screen);
            data
        })
    }
}

#[cfg(test)]
mod content;

#[cfg(test)]
mod tests {
    use super::*;
    const LEFT: Rect = Rect::new(-128, -20, 0, 60);
    fn test_scene() -> Scene {
        Scene::new(
            LEFT,
            vec![LEFT],
            vec![Surface {
                rect: LEFT,
                opaque: true,
                source: Some((123, 456)),
                ..Default::default()
            }],
        )
    }
    #[test]
    fn normal_desktop_never_uses_gpu_and_transfer_failures_fall_back() {
        let image = || crate::scroll::fixture(128, 80, 0);
        let gdi = freeze_with(|| Ok(test_scene()), |_| Ok(image()), |_| panic!()).unwrap();
        assert!(gdi.composed.is_empty());
        for malformed in [true, false] {
            let gpu = freeze_with(
                || Ok(test_scene()),
                |_| {
                    if malformed {
                        Ok(crate::scroll::fixture(24, 20, 0))
                    } else {
                        anyhow::bail!("GDI")
                    }
                },
                |_| Ok(image()),
            )
            .unwrap();
            assert_eq!(gpu.composed, [LEFT]);
            assert_eq!(gpu.bitmap.bytes, gdi.bitmap.bytes);
        }
        assert!(
            freeze_with(
                || Ok(test_scene()),
                |_| anyhow::bail!("GDI"),
                |_| anyhow::bail!("no surface")
            )
            .is_err()
        );
    }
    #[test]
    fn black_desktop_is_kept_without_a_second_capture() {
        let black = || Bitmap {
            width: 128,
            height: 80,
            bytes: [0, 0, 0, 255].repeat(128 * 80),
        };
        let original = freeze_with(
            || Ok(test_scene()),
            |_| Ok(black()),
            |_| panic!("a valid black frame must not request another capture"),
        )
        .unwrap();
        assert!(original.composed.is_empty());
        assert_eq!(original.bitmap.bytes, black().bytes);
    }

    #[test]
    fn fallback_is_masked_and_refuses_a_changed_exclusion() {
        let with_mask = |rect| {
            Scene::new(
                LEFT,
                vec![LEFT],
                vec![Surface {
                    rect,
                    exclusion: Some(123),
                    ..Default::default()
                }],
            )
        };
        let mask = Rect::new(-128, -20, -95, 40);
        let protected = with_mask(mask);
        let gpu = freeze_with(
            || Ok(protected.clone()),
            |_| anyhow::bail!("GDI"),
            |_| Ok(crate::scroll::fixture(128, 80, 0)),
        )
        .unwrap();
        assert_eq!(&gpu.bitmap.bytes[..4], &[57, 46, 40, 255]);
        assert!(recover_with(&protected, LEFT, || panic!(), |_| panic!()).is_err());
        let mut scenes = [test_scene(), protected.clone()].into_iter();
        assert!(
            freeze_with(
                || Ok(scenes.next().unwrap()),
                |_| anyhow::bail!("GDI"),
                |_| Ok(crate::scroll::fixture(128, 80, 0))
            )
            .is_err()
        );
        let mut scenes = [test_scene(), protected].into_iter();
        assert!(
            recover_with(
                &test_scene(),
                LEFT,
                || Ok(scenes.next().unwrap()),
                |_| Ok(crate::scroll::fixture(128, 80, 0))
            )
            .is_err()
        );
        let restricted = with_mask(LEFT);
        assert!(
            freeze_with(
                || Ok(restricted.clone()),
                |_| anyhow::bail!("GDI"),
                |_| panic!()
            )
            .is_err()
        );
    }
    #[test]
    fn window_capture_requires_the_same_permitted_visible_source() {
        let scene = test_scene();
        let read = |target| {
            assert_eq!(target, Some((123, 456, LEFT)));
            Ok(crate::scroll::fixture(128, 80, 0))
        };
        assert!(recover_with(&scene, LEFT, || Ok(scene.clone()), read).is_ok());
        let mut moved = scene.clone();
        moved.windows[0].source = Some((123, 999));
        assert!(recover_with(&scene, LEFT, || Ok(moved.clone()), |_| panic!()).is_err());
        moved.windows[0].rect.right = -14;
        assert_eq!(source(&moved, LEFT), None);
        let mut unknown = scene.clone();
        unknown.windows[0].source = None;
        unknown.unverified.push((123, LEFT));
        let mut previously_blocked = unknown.clone();
        previously_blocked
            .protected
            .push(crate::frame::Restriction {
                hwnd: 123,
                visible: vec![],
                app: None,
            });
        assert!(
            recover_with(
                &previously_blocked,
                LEFT,
                || Ok(unknown.clone()),
                |_| panic!()
            )
            .is_err()
        );
        let black = Bitmap {
            width: 128,
            height: 80,
            bytes: [0, 0, 0, 255].repeat(128 * 80),
        };
        assert!(recover_with(&scene, LEFT, || Ok(scene.clone()), |_| Ok(black)).is_err());
    }

    #[test]
    fn transitions_are_neutral_recoverable_and_clipped() {
        use Status::*;
        let r = Rect::new(-100, -50, 0, 50);
        let scene = |x| {
            Ok(Scene::new(
                r,
                vec![r],
                vec![Surface {
                    rect: Rect::new(x, -100, x + 100, 80),
                    exclusion: Some(1),
                    opaque: true,
                    ..Default::default()
                }],
            ))
        };
        let read = || Ok(crate::scroll::fixture(100, 100, 0));
        let mut guard = Guard::default();
        assert_eq!(guard.grab(r, || scene(-100), || panic!()).status, Protected);
        for (x, expected) in [
            (-80, Moving),
            (-80, Partial),
            (-25, Moving),
            (0, Moving),
            (0, Clear),
            (-50, Moving),
            (-50, Partial),
            (10, Moving),
            (10, Clear),
        ] {
            let f = guard.grab(r, || scene(x), read);
            assert_eq!(f.status, expected);
            if expected == Moving {
                assert_eq!(f.image.bytes, Frame::hold(r, Moving).image.bytes)
            }
            if expected == Partial {
                assert_eq!(f.image.bytes[..4], read().unwrap().bytes[..4]);
                assert_eq!(f.image.bytes[396..400], [57, 46, 40, 255]);
            }
        }
        let mut x = 0;
        let f = guard.grab(
            r,
            || {
                let s = scene(x);
                x -= 40;
                s
            },
            read,
        );
        assert_eq!(f.status, Moving);
        assert_eq!(f.image.bytes, Frame::hold(r, Moving).image.bytes);
        assert_eq!(
            guard
                .grab(r, || scene(-40), || anyhow::bail!("read"))
                .status,
            Transfer
        );
        assert_eq!(
            guard.grab(r, || anyhow::bail!("layout"), read).status,
            Layout
        );
        assert_eq!(guard.grab(r, || scene(-40), read).status, Partial);
    }
    #[test]
    fn unknown_is_not_proof_but_lost_confirmation_holds() {
        let r = Rect::new(0, 0, 100, 100);
        let unknown = || {
            let mut s = Scene::new(r, vec![r], vec![]);
            s.unverified.push((42, r));
            Ok(s)
        };
        assert_eq!(
            Guard::default()
                .grab(r, unknown, || Ok(crate::scroll::fixture(100, 100, 0)))
                .status,
            Status::Clear
        );
        let mut g = Guard::with_known(vec![42]);
        for _ in 0..3 {
            assert_eq!(g.grab(r, unknown, || panic!()).status, Status::Layout)
        }
        assert_eq!(
            g.grab(
                r,
                || Ok(Scene::new(r, vec![r], vec![])),
                || Ok(crate::scroll::fixture(100, 100, 0))
            )
            .status,
            Status::Clear
        );
    }

    #[test]
    fn gdi_transfer_from_synthetic_dc() {
        unsafe {
            let mut src = Dib {
                dc: CreateCompatibleDC(null_mut()),
                bmp: null_mut(),
                old: null_mut(),
            };
            assert!(!src.dc.is_null());
            let pixels = [0x00112233u32, 0x00AABBCC, 0x00445566, 0x00778899];
            src.bmp = CreateBitmap(2, 2, 1, 32, pixels.as_ptr().cast());
            src.old = SelectObject(src.dc, src.bmp);
            assert!(!src.old.is_null());
            let bmp = transfer(src.dc, Rect::new(0, 0, 2, 2), SRCCOPY | CAPTUREBLT).unwrap();
            assert_eq!(
                bmp.bytes,
                [
                    51, 34, 17, 255, 204, 187, 170, 255, 102, 85, 68, 255, 153, 136, 119, 255
                ]
            );
        }
    }

    #[test]
    #[ignore = "own real WDA window over synthetic pixels, requires FFmpeg"]
    fn restricted_session_keeps_footage() {
        use crate::{
            mic::{Controls, PAUSE, RUN, STOP},
            video::Encoder,
        };
        use std::{os::windows::process::CommandExt, process::Command};
        let area = Rect::new(64, 80, 384, 260);
        let mut guard = Guard::default();
        let mut enc = Encoder::start(320, 180, Default::default()).unwrap();
        let mut checks = Vec::new();
        let ctrl = Controls::default();
        ctrl.start_clock();
        unsafe {
            let h = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
                windows_sys::core::w!("STATIC"),
                windows_sys::core::w!("DeskTwill synthetic mask"),
                WS_POPUP,
                64,
                80,
                320,
                180,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!h.is_null());
            assert_ne!(SetLayeredWindowAttributes(h, 0, 230, LWA_ALPHA), 0);
            let at = |x| {
                assert_ne!(
                    SetWindowPos(
                        h,
                        HWND_TOP,
                        x,
                        80,
                        320,
                        180,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW
                    ),
                    0
                )
            };
            let scene = || {
                Ok(Scene::new(
                    area,
                    vec![area],
                    surface(h, area)?.into_iter().collect(),
                ))
            };
            for n in 0..120 {
                if n == 35 {
                    ctrl.set(PAUSE);
                    let elapsed = ctrl.elapsed();
                    for x in [62, 401, 102, 86, 64] {
                        at(x)
                    }
                    assert_eq!(ctrl.elapsed(), elapsed);
                    ctrl.set(RUN);
                }
                let x = match n {
                    0..=4 | 20..=34 => 224,
                    35..=49 | 59..=76 | 115.. => 64,
                    50..=58 => 68 + 25 * (n - 50),
                    _ => 384,
                };
                at(x);
                let permitted = (59..=69).contains(&n);
                assert_ne!(
                    SetWindowDisplayAffinity(
                        h,
                        if permitted {
                            WDA_NONE
                        } else {
                            WDA_EXCLUDEFROMCAPTURE
                        }
                    ),
                    0
                );
                let frame = guard.grab(area, scene, || {
                    ensure!(!(90..=99).contains(&n), "injected failure");
                    Ok(Bitmap {
                        width: 320,
                        height: 180,
                        bytes: [210, 16 + n as u8, 244, 255].repeat(320 * 180),
                    })
                });
                if n == 0 {
                    assert_eq!(frame.status, Status::Partial)
                }
                if (35..=49).contains(&n) || n >= 115 {
                    assert_eq!(frame.status, Status::Protected)
                }
                if (60..=69).contains(&n) || (102..=114).contains(&n) {
                    assert_eq!(frame.status, Status::Clear)
                }
                if (90..=99).contains(&n) {
                    assert_eq!(frame.status, Status::Transfer)
                }
                let cut = match frame.status {
                    Status::Clear => 320,
                    Status::Partial => x - 64,
                    _ => 0,
                };
                if !permitted && x < 384 {
                    assert!(cut <= x - 64)
                }
                checks.push(cut);
                enc.push(&frame.image).unwrap();
            }
            ctrl.set(STOP);
            DestroyWindow(h);
        }
        let rec = enc.finish().unwrap();
        assert_eq!(rec.frames, 120);
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("protected-session.mp4");
        rec.save(&path).unwrap();
        if cfg!(feature = "visual-tests") {
            rec.save(".local/previews/protection.mp4".as_ref()).unwrap()
        }
        let decoded = Command::new(rec.ffmpeg())
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"])
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(decoded.status.success());
        assert_eq!(decoded.stdout.len(), 120 * 320 * 180 * 4);
        let mut hidden = 0;
        for (n, (bytes, cut)) in decoded
            .stdout
            .as_chunks::<{ 320 * 180 * 4 }>()
            .0
            .iter()
            .zip(checks)
            .enumerate()
        {
            for (i, p) in bytes.as_chunks::<4>().0.iter().enumerate() {
                if i % 320 >= cut as usize {
                    assert!(p[2] < 100, "sentinel leaked at {n}, pixel {i}: {p:?}");
                    hidden += 1
                } else {
                    assert!(p[2] > 170, "retained area missing at {n}, pixel {i}")
                }
            }
        }
        println!(
            "Real WDA transitions, pause, stop under full exclusion: 120 decoded frames, {hidden} masked pixels, no sentinel leakage"
        );
    }
    #[test]
    #[ignore = "shows a layered window at fixed test coordinates"]
    fn real_affinity_on_own_layered_window() {
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW,
                windows_sys::core::w!("STATIC"),
                windows_sys::core::w!("DeskTwill test"),
                WS_POPUP,
                0,
                0,
                80,
                50,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!hwnd.is_null());
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            assert!(!is_protected(hwnd));
            let desktop = Rect::new(0, 0, 640, 480);
            assert!(surface(hwnd, desktop).unwrap().is_none());
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            assert!(surface(hwnd, desktop).unwrap().unwrap().exclusion.is_none());
            assert!(surface(hwnd, desktop).unwrap().unwrap().opaque);
            SetLayeredWindowAttributes(hwnd, 0, 160, LWA_ALPHA);
            assert!(!surface(hwnd, desktop).unwrap().unwrap().opaque);
            SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
            assert!(surface(hwnd, desktop).unwrap().is_none());
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            for affinity in [WDA_MONITOR, WDA_EXCLUDEFROMCAPTURE] {
                assert_ne!(SetWindowDisplayAffinity(hwnd, affinity), 0);
                let target = surface(hwnd, desktop).unwrap().unwrap();
                assert_eq!(target.exclusion, Some(hwnd as usize));
                let scene = Scene::new(desktop, vec![desktop], vec![target]);
                assert!(scene.blocked(scene.hover(Point::new(10, 10))));
            }
            assert_ne!(SetWindowRgn(hwnd, CreateRectRgn(0, 0, 24, 31), 1), 0);
            let cropped = surface(hwnd, desktop).unwrap().unwrap();
            assert_eq!(cropped.rect, Rect::new(0, 0, 24, 31));
            assert!(
                cropped
                    .rect
                    .intersection(Rect::new(24, 0, 60, 40))
                    .is_none()
            );
            DestroyWindow(hwnd);
            assert!(!is_protected(null_mut()));
        }
    }
}
