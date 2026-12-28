//! Read only a window that this test creates and paints. Never acquire the
//! desktop DC. Only exact, validated fixture frames may reach a file.
use super::*;
use crate::{
    annotation::{self, Editor},
    output::save_png,
    video::{Encoder, encoder_path},
};
use std::{os::windows::process::CommandExt, process::Command};
const AREA: Rect = Rect::new(80, 80, 400, 260);
const CLIENT: Rect = Rect::new(0, 0, 320, 180);
struct Card(HWND);
impl Drop for Card {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
impl Card {
    fn new() -> Self {
        unsafe {
            let h = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
                windows_sys::core::w!("STATIC"),
                windows_sys::core::w!("DeskTwill · 自建色卡"),
                WS_POPUP,
                AREA.x,
                AREA.y,
                320,
                180,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!h.is_null());
            assert_ne!(SetLayeredWindowAttributes(h, 0, 255, LWA_ALPHA), 0);
            Self(h)
        }
    }
    fn place(&self, x: i32, restricted: bool) {
        unsafe {
            assert_ne!(
                SetWindowPos(
                    self.0,
                    HWND_TOPMOST,
                    x,
                    AREA.y,
                    320,
                    180,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE
                ),
                0
            );
            self.restrict(restricted);
        }
    }
    fn restrict(&self, restricted: bool) {
        unsafe {
            assert_ne!(
                SetWindowDisplayAffinity(
                    self.0,
                    if restricted {
                        WDA_EXCLUDEFROMCAPTURE
                    } else {
                        WDA_NONE
                    }
                ),
                0
            );
            assert_eq!(affinity(self.0), Some(restricted));
            UpdateWindow(self.0);
        }
    }
    fn paint(&self, image: &Bitmap) {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 320,
                biHeight: -180,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = GetDC(self.0);
            assert!(!dc.is_null());
            let rows = SetDIBitsToDevice(
                dc,
                0,
                0,
                320,
                180,
                0,
                0,
                0,
                180,
                image.bytes.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
            ReleaseDC(self.0, dc);
            assert_eq!(rows, 180);
            assert_ne!(GdiFlush(), 0);
            assert!(DwmFlush() >= 0);
        }
    }
    fn read_allowed(&self, expected: &Bitmap) -> Bitmap {
        assert_eq!(affinity(self.0), Some(false));
        unsafe {
            let dc = GetDC(self.0);
            assert!(!dc.is_null());
            let result = transfer(dc, CLIENT, SRCCOPY);
            ReleaseDC(self.0, dc);
            let image = result.unwrap();
            assert!(
                image.bytes == expected.bytes,
                "owned window client pixels differ"
            );
            image
        }
    }
    fn scene(&self) -> Result<Scene> {
        self.scene_in(AREA)
    }
    fn scene_in(&self, area: Rect) -> Result<Scene> {
        Ok(Scene::new(
            area,
            vec![area],
            surface(self.0, area)?.into_iter().collect(),
        ))
    }
}
fn card(frame: i32) -> Bitmap {
    let mut b = Bitmap {
        width: 320,
        height: 180,
        bytes: [60, 35, 25, 255].repeat(320 * 180),
    };
    let shade = if frame < 45 {
        [139, 237, 198, 255]
    } else {
        [67, 169, 253, 255]
    };
    for y in 92..145 {
        let x = (frame * 3 % 225 + 20) as usize;
        b.bytes.as_chunks_mut::<4>().0[y * 320 + x..y * 320 + x + 52].fill(shade)
    }
    annotation::sample_text(
        &mut b,
        CLIENT,
        Point::new(20, 16),
        &format!("DeskTwill    /    TEST   {frame:02}"),
        22,
        0xffffff,
    )
    .unwrap();
    annotation::sample_text(
        &mut b,
        CLIENT,
        Point::new(20, 53),
        "自建窗口    ·    动态色卡",
        15,
        0xc7c8ff,
    )
    .unwrap();
    b
}
fn on_backdrop(content: &Bitmap, dx: usize) -> Bitmap {
    let mut b = Bitmap {
        width: 320,
        height: 180,
        bytes: [215, 209, 224, 255].repeat(320 * 180),
    };
    for y in 0..180 {
        let i = y * 320 * 4;
        b.bytes[i + dx * 4..i + 1280].copy_from_slice(&content.bytes[i..i + (320 - dx) * 4])
    }
    b
}

#[test]
#[ignore = "overlaps two windows at fixed test coordinates"]
fn foreground_composition_and_cutouts_preserve_only_visible_masks() {
    // Use the system's actual order, but inspect only the two test HWNDs.
    unsafe extern "system" fn pair(hwnd: HWND, data: LPARAM) -> i32 {
        let (targets, order) = unsafe { &mut *(data as *mut ([HWND; 2], Vec<HWND>)) };
        if targets.contains(&hwnd) {
            order.push(hwnd);
        }
        1
    }
    crate::native::init();
    let back = Card::new();
    back.place(AREA.x, true);
    let exe = std::env::current_exe().unwrap();
    assert_eq!(
        app_name(back.0).as_deref(),
        exe.file_stem().unwrap().to_str()
    );
    let front = Card(unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            windows_sys::core::w!("STATIC"),
            windows_sys::core::w!("Foreground"),
            WS_POPUP,
            AREA.x,
            AREA.y,
            AREA.width(),
            AREA.height(),
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    });
    assert!(!front.0.is_null());
    unsafe {
        ShowWindow(front.0, SW_SHOWNOACTIVATE);
    }
    let scene = || {
        let mut pair_order = ([front.0, back.0], Vec::<HWND>::new());
        assert_ne!(
            unsafe { EnumWindows(Some(pair), (&raw mut pair_order) as LPARAM) },
            0
        );
        assert_eq!(pair_order.1.len(), 2);
        let mut windows = Vec::new();
        for h in pair_order.1 {
            windows.push(surface(h, AREA)?.unwrap());
        }
        Ok(Scene::new(AREA, vec![AREA], windows))
    };
    let image = card(12);
    let snap = freeze_with(scene, |_| Ok(image.clone()), |_| panic!()).unwrap();
    assert!(snap.scene.windows[0].opaque && snap.scene.windows[0].source.is_none());
    assert!(!snap.scene.blocked(AREA));
    assert_eq!(
        snap.scene.exclusions().collect::<Vec<_>>(),
        [back.0 as usize]
    );
    assert!(snap.bitmap.crop(&snap.scene, AREA).unwrap().bytes == image.bytes);

    unsafe {
        let region = CreateRectRgn(0, 0, 320, 180);
        let hole = CreateRectRgn(30, 20, 90, 70);
        assert_eq!(CombineRgn(region, region, hole, RGN_DIFF), COMPLEXREGION);
        DeleteObject(hole);
        assert_ne!(SetWindowRgn(front.0, region, 1), 0);
    }
    let hole = Rect::new(AREA.x + 30, AREA.y + 20, AREA.x + 90, AREA.y + 70);
    let snap = freeze_with(scene, |_| Ok(image.clone()), |_| panic!()).unwrap();
    assert_eq!(snap.scene.masks(AREA), [hole]);
    assert!(snap.bitmap.crop(&snap.scene, hole).is_err());
    let mut expected = image;
    expected.mask(AREA, &[hole]);
    assert!(snap.bitmap.bytes == expected.bytes);
    assert!(snap.bitmap.crop(&snap.scene, AREA).unwrap().bytes == expected.bytes);

    back.place(AREA.x, true);
    let reversed = scene().unwrap();
    assert!(reversed.covered(AREA));
    assert!(Guard::default().grab(AREA, scene, || panic!()).status == Status::Protected);
}

#[test]
#[ignore = "one Windows.Graphics.Capture frame of our own synthetic window only"]
fn allowed_window_surface() {
    crate::native::init();
    let w = Card::new();
    let area = crate::native::show_test_window(w.0, 320, 180).unwrap();
    println!("Owned card at {area:?} without activation");
    assert!(crate::native::aligned(w.0, area));
    let scene = || w.scene_in(area);
    w.restrict(false);
    let pattern = card(34);
    w.paint(&pattern);
    let part = Rect::new(area.x + 3, area.y + 84, area.right - 2, area.bottom - 15);
    let actual = recover_with(&scene().unwrap(), part, scene, |target| {
        let (handle, pid, bounds) = target.expect("expected single-window source");
        assert_eq!(pid, std::process::id());
        assert_eq!(handle, w.0 as usize);
        composition::window(handle, bounds, part)
    })
    .unwrap();
    let expected = pattern.crop(&scene().unwrap(), part).unwrap();
    assert!(actual.fits(part));
    let off = actual
        .bytes
        .iter()
        .zip(expected.bytes)
        .filter(|(a, b)| a.abs_diff(*b) > 2)
        .count();
    assert_eq!(off, 0, "unexpected surface pixels");
    w.restrict(true);
    assert!(recover_with(&scene().unwrap(), part, scene, |_| panic!()).is_err());
    assert!(composition::window(w.0 as usize, area, part).is_err());
    println!("WGC owned window: 315 x 81 cropped pixels matched, protected request declined");
}

#[test]
#[ignore = "real self-painted HWND and local MP4 decode, no desktop or input"]
fn allowed_content_png_and_video() {
    crate::native::init();
    let w = Card::new();
    let temp = tempfile::tempdir().unwrap();
    let mut enc = Encoder::start(320, 180).unwrap();
    let mut guard = Guard::default();
    let mut expected = Vec::new();
    let mut visible = 0;
    for n in 0..90 {
        let dx = match n {
            0..=7 => 320,
            8..=27 => (28 - n) * 14,
            _ => 0,
        };
        let protected = (36..54).contains(&n);
        w.place(AREA.x + dx, protected);
        let pattern = card(n);
        w.paint(&pattern);
        let read = || {
            assert!(!protected, "no protected read");
            Ok(on_backdrop(&w.read_allowed(&pattern), dx as usize))
        };
        let frame = guard.grab(AREA, || w.scene(), read);
        if protected {
            assert_eq!(frame.status, Status::Protected)
        } else if n == 54 {
            assert_eq!(frame.status, Status::Moving)
        } else {
            assert_eq!(frame.status, Status::Clear);
            assert!(frame.image.bytes == on_backdrop(&pattern, dx as usize).bytes);
            if dx < 320 {
                visible += 1
            }
        }
        if matches!(n, 20 | 34 | 72) {
            let snap =
                freeze_with(|| w.scene(), |_| read(), |_| panic!("unexpected fallback")).unwrap();
            let output = annotation::compose(&snap, &Editor::default(), AREA).unwrap();
            let png = temp.path().join("result.png");
            save_png(&png, output.clone()).unwrap();
            let mut decoded = image::open(png).unwrap().into_rgba8();
            for p in decoded.pixels_mut() {
                p.0.swap(0, 2)
            }
            assert!(decoded.as_raw() == &frame.image.bytes);
            if cfg!(feature = "visual-tests") {
                save_png(format!(".local/previews/owned-{n}.png").as_ref(), output).unwrap();
            }
        }
        enc.push(&frame.image).unwrap();
        expected.push(frame.image);
    }
    drop(w);
    let rec = enc.finish().unwrap();
    let data = Command::new(encoder_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&rec.path)
        .args(["-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert!(data.status.success());
    assert_eq!(data.stdout.len(), 90 * 320 * 180 * 4);
    let mut worst = 0f32;
    for (n, (bytes, b)) in data
        .stdout
        .as_chunks::<{ 320 * 180 * 4 }>()
        .0
        .iter()
        .zip(expected)
        .enumerate()
    {
        let sum = bytes
            .iter()
            .zip(&b.bytes)
            .map(|(a, b)| a.abs_diff(*b) as u32)
            .sum::<u32>();
        worst = worst.max(sum as f32 / (320. * 180. * 3.));
        if (36..=54).contains(&n) {
            assert!(bytes.as_chunks::<4>().0.iter().all(|p| p[1] < 100));
        } else if n >= 28 {
            let i = (110 * 320 + (n * 3 % 225) + 40) * 4;
            assert!(bytes[i + 1] > 146 && bytes[i + 2] > 162);
        }
    }
    assert!(worst < 7.);
    assert_eq!(visible, 63);
    if cfg!(feature = "visual-tests") {
        rec.save(".local/previews/window-content.mp4".as_ref())
            .unwrap()
    }
    println!(
        "Owned HWND exact GDI client readback, 3 exact PNGs, {visible} visible content + 8 outside + 18 excluded + 1 transition, 90 MP4 frames, worst RGB MAE {worst:.3}"
    );
}
