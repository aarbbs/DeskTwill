//! Opt-in UI smoke test. Both the desktop source and the final sink are replaced.
//! All input is addressed to our own HWNDs. Never sends system-wide keyboard input.
use super::*;
use crate::{
    frame::{Scene, Surface},
    geometry::Rect,
};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{LPARAM, POINT},
    Graphics::Gdi::ClientToScreen,
    System::DataExchange::GetClipboardSequenceNumber,
    UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

static OBSERVED: AtomicU32 = AtomicU32::new(0);
pub(super) fn observed(bit: u32) {
    OBSERVED.fetch_or(bit, Ordering::SeqCst);
}
static WELCOME_FRAMES: AtomicU32 = AtomicU32::new(0);
pub(super) fn welcome_frame(visible: bool) {
    WELCOME_FRAMES.fetch_or(if visible { 2 } else { 1 }, Ordering::SeqCst);
}
fn launcher_rect(h: HWND) -> (i32, i32, i32, i32) {
    let mut bounds = windows_sys::Win32::Foundation::RECT::default();
    assert_ne!(unsafe { GetWindowRect(h, &mut bounds) }, 0);
    (bounds.left, bounds.top, bounds.right, bounds.bottom)
}
static CALLS: AtomicU32 = AtomicU32::new(0);
pub(super) static TRAY_REQUESTED: AtomicBool = AtomicBool::new(false);
static RETRIES: AtomicU32 = AtomicU32::new(0);
static AUTO_COPIES: AtomicU32 = AtomicU32::new(0);
pub(super) static HOTKEY_THREAD: AtomicU32 = AtomicU32::new(0);
static OUTPUT: Mutex<Vec<(Action, u32, u32)>> = Mutex::new(Vec::new());
static TEXT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
pub(super) fn accept_text(bytes: Vec<u8>) {
    *TEXT.lock().unwrap() = bytes;
}
const AREA: Rect = Rect::new(50, 50, 950, 610);
pub(super) fn starting_restricted() -> bool {
    CALLS.load(Ordering::SeqCst) == 13
}
fn synthetic() -> Result<Snapshot> {
    let n = CALLS.fetch_add(1, Ordering::SeqCst) + 1;
    if (7..=13).contains(&n) {
        let mut scene = sample::scene()?;
        if n == 13 {
            scene.scene.protected = vec![crate::frame::Restriction {
                hwnd: 1,
                visible: vec![Rect::new(190, 190, 550, 390)],
                app: Some("远山日记".into()),
            }];
            scene.bitmap.redact(&scene.scene);
        }
        if n == 8 {
            let b = crate::ocr::fixture();
            for (y, row) in b.bytes.as_chunks::<{ 560 * 4 }>().0.iter().enumerate() {
                let offset = ((y + 92) * 1000 + 100) * 4;
                scene.bitmap.bytes[offset..offset + row.len()].copy_from_slice(row);
            }
            #[cfg(feature = "visual-tests")]
            output::save_png(".local/previews/ocr-source.png".as_ref(), b)?;
        }
        return Ok(scene);
    }
    let foreground = Rect::new(150, 150, 600, 400);
    let mut scene = Scene::new(
        AREA,
        vec![AREA],
        vec![
            Surface {
                rect: foreground,
                opaque: true,
                ..Default::default()
            },
            Surface {
                rect: if n == 3 {
                    Rect::new(200, 190, 900, 460)
                } else {
                    Rect::new(710, 150, 900, 350)
                },
                exclusion: (n < 15).then_some(1),
                opaque: true,
                ..Default::default()
            },
        ],
    );
    if let Some(mask) = scene.protected.first_mut() {
        mask.app = Some("DeskTwill".into());
    }
    let mut bitmap = Bitmap {
        width: 900,
        height: 560,
        bytes: Vec::with_capacity(900 * 560 * 4),
    };
    for y in 0..560 {
        for x in 0..900 {
            bitmap.bytes.extend(
                if matches!(n, 16 | 17) && (100..550).contains(&x) && (100..350).contains(&y) {
                    [0, 0, 0, 255]
                } else if (100..550).contains(&x) && (100..350).contains(&y) {
                    [222, 244, 232, 255]
                } else {
                    [(x / 5 + 70) as u8, (y / 5 + 100) as u8, 75, 255]
                },
            );
        }
    }
    if n == 3 {
        bitmap.blit(AREA, &recovered_card()?, foreground, foreground)?;
        assert!(!scene.blocked(foreground));
    }
    bitmap.redact(&scene);
    Ok(Snapshot {
        scene,
        bitmap,
        composed: vec![],
    })
}

fn recovered_card() -> Result<Bitmap> {
    let example = sample::scene()?;
    example
        .bitmap
        .crop(&example.scene, Rect::new(495, 168, 945, 418))
}

fn recover(_: &Scene, r: Rect) -> Result<Bitmap> {
    RETRIES.fetch_add(1, Ordering::SeqCst);
    assert_eq!(r, Rect::new(150, 150, 600, 400));
    if CALLS.load(Ordering::SeqCst) == 17 {
        anyhow::bail!("no alternative frame");
    }
    recovered_card()
}

fn sink(h: HWND, action: Action, image: Cow<'_, Bitmap>) -> Result<Option<&'static str>> {
    let image = image.as_ref();
    match CALLS.load(Ordering::SeqCst) {
        3 | 18 => assert!(image.bytes == recovered_card()?.bytes),
        16 | 17 => assert!(image.bytes == [0, 0, 0, 255].repeat(450 * 250)),
        _ => {}
    }
    if action == Action::Save {
        // Exercise the real modal dialog without writing a file, even on accidental confirmation.
        assert!(output::save_path(h)?.is_none());
        return Ok(None);
    }
    if image.width == 800 {
        // Coordinates are relative to the window, just like the gestures below.
        let pixel = |x: usize, y: usize| image.bytes.as_chunks::<4>().0[(y - 92) * 800 + x - 100];
        let tile = pixel(135, 434);
        assert_eq!(tile[3], 255);
        assert_ne!(tile, [0xf2, 0xfc, 0xff, 255]); // original paper
        assert_eq!(tile, pixel(146, 445)); // default 12 px tile
        assert_eq!(pixel(220, 345), [0x37, 0x27, 0x17, 255]); // solid ink
        assert_eq!(pixel(678, 475), [0x47, 0x39, 0x13, 255]); // classic on navy
        assert_ne!(pixel(703, 492), pixel(678, 475)); // averaged lettering
        assert_eq!(pixel(703, 492), pixel(708, 496));
        #[cfg(feature = "visual-tests")]
        output::save_png(".local/previews/annotated.png".as_ref(), image.clone())?;
    }
    if image.width == 480 {
        let pixel = |x: usize, y: usize| image.bytes.as_chunks::<4>().0[y * 480 + x];
        assert_eq!(pixel(61, 61), [57, 46, 40, 255]);
        assert_ne!(pixel(2, 2), [57, 46, 40, 255]);
        #[cfg(feature = "visual-tests")]
        output::save_png(".local/previews/partial-export.png".as_ref(), image.clone())?;
    }
    if image.width == 360 {
        assert!(image.bytes == sample::itinerary()?.bytes);
        if CALLS.load(Ordering::SeqCst) == 11 && AUTO_COPIES.fetch_add(1, Ordering::SeqCst) == 0 {
            anyhow::bail!("剪贴板正忙，请重试");
        }
        #[cfg(feature = "visual-tests")]
        output::save_png(".local/previews/scroll.png".as_ref(), image.clone())?;
    }
    OUTPUT
        .lock()
        .unwrap()
        .push((action, image.width, image.height));
    Ok(Some("测试完成"))
}

struct Query<'a> {
    title: &'a str,
    visible: bool,
    handle: HWND,
}
unsafe extern "system" fn visit(h: HWND, data: LPARAM) -> i32 {
    unsafe {
        let q = &mut *(data as *mut Query);
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        if pid != std::process::id() || (q.visible && IsWindowVisible(h) == 0) {
            return 1;
        }
        let mut buf = [0u16; 80];
        let n = GetWindowTextW(h, buf.as_mut_ptr(), 80) as usize;
        if String::from_utf16_lossy(&buf[..n]) == q.title {
            q.handle = h;
            return 0;
        }
        1
    }
}
fn find(title: &str, visible: bool) -> HWND {
    let mut q = Query {
        title,
        visible,
        handle: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(visit), (&raw mut q) as isize);
    }
    q.handle
}
fn pause(ms: u64) {
    thread::sleep(Duration::from_millis(ms));
}
fn wait(title: &str) -> HWND {
    let start = Instant::now();
    loop {
        let h = find(title, true);
        if !h.is_null() {
            pause(180);
            return h;
        }
        assert!(
            start.elapsed() < Duration::from_secs(6),
            "waiting for {title}"
        );
        pause(30);
    }
}
fn key(h: HWND, vk: u16) {
    unsafe {
        assert_ne!(PostMessageW(h, WM_KEYDOWN, vk as usize, 1), 0);
        PostMessageW(h, WM_KEYUP, vk as usize, 0xc0000001);
    }
}
fn mouse(h: HWND, msg: u32, x: i32, y: i32) {
    unsafe {
        assert_ne!(
            PostMessageW(
                h,
                msg,
                (msg == WM_LBUTTONDOWN) as usize,
                (x | (y << 16)) as isize
            ),
            0
        );
    }
    pause(40);
}
fn click(h: HWND, x: i32, y: i32) {
    mouse(h, WM_MOUSEMOVE, x, y);
    mouse(h, WM_LBUTTONDOWN, x, y);
    mouse(h, WM_LBUTTONUP, x, y);
}
fn wheel(h: HWND, x: i32, y: i32, notches: i16) {
    let mut p = POINT { x, y };
    unsafe {
        assert_ne!(ClientToScreen(h, &mut p), 0);
        let pos = (p.x as u16 as u32) | ((p.y as u16 as u32) << 16);
        let delta = (notches * WHEEL_DELTA as i16) as u16 as usize;
        assert_ne!(PostMessageW(h, WM_MOUSEWHEEL, delta << 16, pos as isize), 0);
    }
    pause(150);
}
fn trigger() {
    let id = HOTKEY_THREAD.load(Ordering::SeqCst);
    unsafe {
        assert_ne!(PostThreadMessageW(id, WM_HOTKEY, 1, 0), 0);
    }
}
fn exercise_library(h: HWND, dpi: i32, dir: &std::path::Path) {
    use crate::store::{Clip, Filter, Store};
    let tap = |x: i32, y: i32| {
        click(h, x * dpi / 96, y * dpi / 96);
        pause(110);
    };
    let preview = || {
        mouse(h, WM_MOUSEMOVE, 8, 8);
        #[cfg(feature = "visual-tests")]
        {
            key(h, VK_F10);
            pause(130);
        }
    };
    let mut db = Store::open(dir).unwrap();
    assert!(db.recording().unwrap().is_none());
    let bounds = launcher_rect(h);
    tap(36, 163); // Notes is the first built-in after Tools.
    pause(220);
    assert_eq!(launcher_rect(h), bounds);
    tap(297, 77);
    type_text(h, "周五的分享会");
    key(h, VK_RETURN);
    pause(80);
    type_text(h, "整理截图，补上操作说明。");
    pause(900);
    let (count, notes) = db.page(Filter::Notes, 0).unwrap();
    assert_eq!(count, 1);
    let id = notes[0].id;
    assert_eq!(
        db.note(id).unwrap(),
        "周五的分享会\n整理截图，补上操作说明。"
    );
    preview();
    tap(36, 474);
    tap(135, 86);
    assert_eq!(launcher_rect(h), bounds);
    tap(619, 87);
    assert!(db.page(Filter::Notes, 0).unwrap().1[0].pinned);
    tap(741, 87);
    preview();
    tap(36, 230);
    assert_eq!(launcher_rect(h), bounds);
    tap(297, 77);
    assert!(db.recording().unwrap().is_none());
    preview();
    tap(574, 331);
    let generation = db.recording().unwrap().expect("explicit opt-in");
    db.record(generation, Clip::Text("会议室 3A  ·  下午两点".into()))
        .unwrap();
    db.record(generation, Clip::Image(sample::itinerary().unwrap()))
        .unwrap();
    db.record(
        generation,
        Clip::Text("出行清单：车票、相机、充电器".into()),
    )
    .unwrap();
    tap(109, 164);
    pause(200);
    key(h, VK_ESCAPE);
    pause(180);
    preview();
    tap(152, 260);
    pause(200);
    preview();
    #[cfg(feature = "visual-tests")]
    assert!(std::path::Path::new(".local/previews/clip-preview.png").is_file());
    // Select a non-leading search hit by keyboard, then convert it.
    tap(176, 120);
    type_text(h, "会议室");
    pause(350);
    key(h, VK_RETURN);
    pause(320);
    tap(633, 87);
    key(h, VK_ESCAPE);
    pause(160);
    let (count, saved) = db.page(Filter::Notes, 0).unwrap();
    assert_eq!(count, 2);
    assert!(db.note(saved[1].id).unwrap().starts_with("会议室"));
    tap(36, 230);
    assert_eq!(launcher_rect(h), bounds);
    tap(297, 77);
    assert!(db.recording().unwrap().is_none());
    tap(304, 481);
    key(h, VK_ESCAPE);
    pause(160);
    assert_eq!(db.page(Filter::All, 0).unwrap().0, 3);
    tap(304, 481);
    tap(574, 331);
    assert_eq!(db.page(Filter::All, 0).unwrap().0, 0);
    assert_eq!(db.page(Filter::Notes, 0).unwrap().0, 2);
    tap(36, 95);
    pause(250);
    assert_eq!(launcher_rect(h), bounds);
    println!("Tools, notes and clipboard have identical window bounds");
    println!(
        "Local notes, autosave, pinning, opt-in, conversion, pause and clear verified with synthetic data"
    );
}

fn exercise(theme_path: &std::path::Path) {
    const MAIN: &str = "DeskTwill";
    const SHOT: &str = "DeskTwill · 截图";
    let h = wait(MAIN);
    let dpi = unsafe { GetDpiForWindow(h) } as i32;
    println!("GPUI launcher at {dpi} dpi");
    let clipboard = unsafe { GetClipboardSequenceNumber() };
    assert!(!theme_path.exists());
    for _ in 0..80 {
        if WELCOME_FRAMES.load(Ordering::SeqCst) == 3 {
            break;
        }
        pause(50);
    }
    assert_eq!(
        WELCOME_FRAMES.load(Ordering::SeqCst),
        3,
        "main view must precede welcome"
    );
    assert!(
        TRAY_REQUESTED.load(Ordering::SeqCst),
        "tray must be requested at startup"
    );
    pause(180);
    #[cfg(feature = "visual-tests")]
    {
        key(h, VK_F10);
        pause(200);
    }
    let bounds = launcher_rect(h);
    let press = |x, y| {
        click(h, x * dpi / 96, y * dpi / 96);
        pause(155);
    };
    let preview = || {
        mouse(h, WM_MOUSEMOVE, 8, 8);
        #[cfg(feature = "visual-tests")]
        {
            pause(65);
            key(h, VK_F10);
            pause(175);
        }
    };
    press(36, 474);
    assert!(
        !theme_path.exists(),
        "welcome must block background controls"
    );
    press(505, 332);
    press(551, 391);
    pause(130);
    let db = crate::store::Store::open(theme_path.parent().unwrap()).unwrap();
    let prefs = || options::Options::load(&db).unwrap();
    assert!(prefs().onboarded);
    assert!(db.recording().unwrap().is_none());
    assert_eq!(db.limit().unwrap(), 50);
    println!("Welcome accepted with no automatic opt-in");
    for (x, expected) in [(684, "light"), (733, "dark"), (615, "system")] {
        press(36, 474);
        assert!(find("DeskTwill · 设置", false).is_null());
        assert_eq!(launcher_rect(h), bounds);
        preview();
        press(x, 126);
        assert_eq!(std::fs::read_to_string(theme_path).unwrap(), expected);
        press(138, 86);
        assert_eq!(launcher_rect(h), bounds);
        preview();
    }
    press(36, 474);
    for y in [145, 189, 233, 277, 321] {
        press(146, y);
        preview();
        match y {
            145 => {
                press(632, 281);
                assert_eq!(prefs().closing, options::Closing::Tray);
                press(544, 281);
                assert_eq!(prefs().closing, options::Closing::Ask);
            }
            189 => {
                press(743, 218);
                key(h, VK_F6);
                pause(160);
                assert_eq!(prefs().keys[1], "F6");
                press(743, 218);
                key(h, VK_F2);
                pause(160);
                assert_eq!(prefs().keys[1], "F2");
            }
            233 => {
                press(742, 244);
                assert!(prefs().capture.pointer);
                press(742, 244);
                assert!(!prefs().capture.pointer);
            }
            277 => {
                assert_eq!(db.limit().unwrap(), 50);
                press(720, 200);
                assert_eq!(db.limit().unwrap(), 100);
            }
            _ => {}
        }
    }
    press(146, 145);
    key(h, VK_ESCAPE);
    pause(220);
    assert_eq!(launcher_rect(h), bounds);
    press(770, 30);
    preview();
    press(36, 474);
    key(h, VK_TAB);
    pause(100);
    key(h, VK_SPACE);
    pause(120);
    key(h, VK_ESCAPE);
    pause(160);
    assert_eq!(prefs().closing, options::Closing::Ask);
    drop(db);
    press(735, 489);
    preview();
    #[cfg(feature = "visual-tests")]
    assert!(std::path::Path::new(".local/previews/shortcuts.png").is_file());
    key(h, VK_ESCAPE);
    pause(250);
    press(36, 474);
    press(735, 126);
    key(h, VK_ESCAPE);
    pause(200);
    assert_eq!(std::fs::read_to_string(theme_path).unwrap(), "dark");
    assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    println!("Single-window settings: five pages, return, theme, shortcuts and preferences");
    exercise_library(h, dpi, theme_path.parent().unwrap());
    assert_eq!(clipboard, unsafe { GetClipboardSequenceNumber() });
    click(h, 165 * dpi / 96, 90 * dpi / 96);
    let overlay = wait(SHOT);
    assert!(native::aligned(overlay, AREA));
    println!(
        "Button launch focused overlay: {}",
        unsafe { GetForegroundWindow() } == overlay
    );
    assert!(find(MAIN, true).is_null());
    click(overlay, 720, 170);
    key(overlay, VK_RETURN);
    pause(150);
    assert!(OUTPUT.lock().unwrap().is_empty());
    assert_eq!(find(SHOT, true), overlay);
    key(overlay, VK_ESCAPE);
    assert_eq!(h, wait(MAIN));
    assert_eq!(clipboard, unsafe { GetClipboardSequenceNumber() });
    println!("Protected selection refused, Esc restored launcher, clipboard sequence unchanged");
    press(36, 474);
    press(685, 126);
    key(h, VK_ESCAPE);
    pause(200);
    assert_eq!(std::fs::read_to_string(theme_path).unwrap(), "light");
    key(h, VK_RETURN);
    let overlay = wait(SHOT);
    mouse(overlay, WM_MOUSEMOVE, 520, 320);
    mouse(overlay, WM_LBUTTONDOWN, 520, 320);
    mouse(overlay, WM_MOUSEMOVE, 200, 120);
    mouse(overlay, WM_LBUTTONUP, 200, 120);
    key(overlay, VK_RETURN);
    wait(MAIN);
    assert!(find(SHOT, true).is_null());
    assert_eq!(*OUTPUT.lock().unwrap(), [(Action::Copy, 320, 200)]);
    println!("Reverse drag and Enter reached mock sink");
    key(h, VK_RETURN);
    let overlay = wait(SHOT);
    click(overlay, 190, 200);
    click(overlay, 190, 200);
    wait(MAIN);
    assert!(find(SHOT, true).is_null());
    assert_eq!(
        OUTPUT.lock().unwrap().last(),
        Some(&(Action::Copy, 450, 250))
    );
    assert_eq!(CALLS.load(Ordering::SeqCst), 3);
    println!("Double-click copied the window directly");
    trigger();
    let overlay = wait(SHOT);
    trigger();
    pause(80);
    assert_eq!(CALLS.load(Ordering::SeqCst), 4);
    click(overlay, 200, 200);
    mouse(overlay, WM_LBUTTONDOWN, 550, 350);
    mouse(overlay, WM_MOUSEMOVE, 560, 360);
    mouse(overlay, WM_LBUTTONUP, 560, 360);
    let dpi = unsafe { GetDpiForWindow(overlay) } as i32;
    let y = if 360 + 66 * dpi / 96 <= 560 {
        360 + 35 * dpi / 96
    } else {
        100 - 35 * dpi / 96
    };
    click(overlay, 560 - 102 * dpi / 96, y);
    let dialog = wait("另存截图");
    unsafe {
        PostMessageW(dialog, WM_CLOSE, 0, 0);
    }
    pause(260);
    assert!(find("另存截图", true).is_null());
    assert_eq!(find(SHOT, true), overlay);
    assert_eq!(OUTPUT.lock().unwrap().len(), 2);
    click(overlay, 560 - 44 * dpi / 96, y);
    wait(MAIN);
    assert_eq!(
        OUTPUT.lock().unwrap().last(),
        Some(&(Action::Copy, 460, 260))
    );
    println!("Hotkey reentry ignored; resize, native Save As cancellation and direct copy passed");
    unsafe {
        ShowWindowAsync(h, SW_MINIMIZE);
    }
    pause(350);
    assert_ne!(unsafe { IsIconic(h) }, 0);
    trigger();
    let overlay = wait(SHOT);
    println!(
        "Hotkey launch while minimized focused overlay: {}",
        unsafe { GetForegroundWindow() } == overlay
    );
    click(overlay, 200, 200);
    click(overlay, 550 - 138 * dpi / 96, 350 + 35 * dpi / 96);
    pause(300);
    assert!(find(SHOT, true).is_null());
    assert_ne!(unsafe { IsIconic(h) }, 0);
    assert_eq!(CALLS.load(Ordering::SeqCst), 5);
    assert_eq!(OUTPUT.lock().unwrap().len(), 3);
    assert_eq!(clipboard, unsafe { GetClipboardSequenceNumber() });
    println!("Minimized launcher stayed minimized after toolbar cancellation");
    trigger();
    let overlay = wait(SHOT);
    if unsafe { GetForegroundWindow() } == overlay {
        key(overlay, VK_ESCAPE);
        println!("Foreground overlay receives Esc directly");
    } else {
        unsafe {
            assert_ne!(PostMessageW(overlay, WM_HOTKEY, native::ESC_ID, 0), 0);
        }
        println!("Background overlay receives scoped Esc hotkey");
    }
    pause(280);
    assert!(find(SHOT, true).is_null());
    assert_eq!(CALLS.load(Ordering::SeqCst), 6);
    assert_eq!(OUTPUT.lock().unwrap().len(), 3);
    assert_eq!(clipboard, unsafe { GetClipboardSequenceNumber() });
    unsafe {
        assert_ne!(
            RegisterHotKey(std::ptr::null_mut(), 92, MOD_NOREPEAT, VK_ESCAPE as u32),
            0
        );
        UnregisterHotKey(std::ptr::null_mut(), 92);
    }
    println!("Escape registration was released");
    edit_and_review();
    manual_refresh(h);
    assert_eq!(clipboard, unsafe { GetClipboardSequenceNumber() });
    println!("All modes ended, clipboard sequence unchanged");
}

fn manual_refresh(main: HWND) {
    const SHOT: &str = "DeskTwill · 截图";
    unsafe {
        ShowWindowAsync(main, SW_RESTORE);
    }
    pause(350);
    let baseline = OUTPUT.lock().unwrap().len();
    trigger();
    let shot = wait(SHOT);
    click(shot, 720, 170);
    // The action card avoids both the selection and the toolbar at this size.
    click(shot, 610, 515);
    assert_eq!(wait("DeskTwill"), main);
    assert_eq!(RETRIES.load(Ordering::SeqCst), 0);
    assert_eq!(OUTPUT.lock().unwrap().len(), baseline);
    trigger();
    let shot = wait(SHOT);
    key(shot, VK_RETURN);
    wait("DeskTwill");
    assert_eq!(
        OUTPUT.lock().unwrap().last(),
        Some(&(Action::Copy, 190, 200))
    );
    println!("Protected window: returned to app, retained area, user-triggered retry succeeded");
    for n in 16..=18 {
        trigger();
        let shot = wait(SHOT);
        click(shot, 190, 200);
        pause(150);
        assert_eq!(RETRIES.load(Ordering::SeqCst), if n == 18 { 1 } else { 0 });
        if n >= 17 {
            key(shot, VK_F5);
        }
        pause(350);
        assert_eq!(RETRIES.load(Ordering::SeqCst), n - 16);
        assert_eq!(OUTPUT.lock().unwrap().len(), baseline + n as usize - 15);
        assert_eq!(find(SHOT, true), shot);
        key(shot, VK_RETURN);
        wait("DeskTwill");
        assert_eq!(
            OUTPUT.lock().unwrap().last(),
            Some(&(Action::Copy, 450, 250))
        );
    }
    assert_eq!(RETRIES.load(Ordering::SeqCst), 2);
    println!("Black selection kept as captured. Only F5 requested new frames");
}

fn drag(h: HWND, points: &[(i32, i32)]) {
    let (x, y) = points[0];
    mouse(h, WM_MOUSEMOVE, x, y);
    mouse(h, WM_LBUTTONDOWN, x, y);
    for &(x, y) in &points[1..] {
        mouse(h, WM_MOUSEMOVE, x, y);
    }
    let (x, y) = *points.last().unwrap();
    mouse(h, WM_LBUTTONUP, x, y);
}
fn type_text(h: HWND, text: &str) {
    for c in text.encode_utf16() {
        unsafe {
            assert_ne!(PostMessageW(h, WM_CHAR, c as usize, 1), 0);
        }
        pause(40);
    }
}
fn edit_and_review() {
    const SHOT: &str = "DeskTwill · 截图";
    const PANEL: &str = "DeskTwill · 采集中";
    trigger();
    let h = wait(SHOT);
    let dpi = unsafe { GetDpiForWindow(h) };
    assert_eq!(dpi, 96, "Extended fixture coordinates use 100% scale");
    click(h, 250, 245);
    click(h, 484, 586);
    drag(h, &[(379, 242), (129, 180)]);
    click(h, 520, 586);
    drag(h, &[(638, 195), (742, 236)]);
    click(h, 556, 586);
    click(h, 489, 154);
    type_text(h, "撤回");
    key(h, VK_ESCAPE);
    pause(120);
    assert_eq!(find(SHOT, true), h);
    click(h, 489, 154);
    type_text(h, "这里集合");
    key(h, VK_RETURN);
    pause(100);
    type_text(h, "准时出发");
    click(h, 592, 586);
    click(h, 590, 638); // blue
    drag(
        h,
        &[(144, 368), (190, 365), (215, 369), (242, 366), (275, 369)],
    );
    // Keyboard selection must activate the same mosaic tool as a mouse click.
    key(h, VK_M);
    pause(100);
    mouse(h, WM_MOUSEMOVE, 135, 434);
    mouse(h, WM_LBUTTONDOWN, 135, 434);
    mouse(h, WM_MOUSEMOVE, 330, 476);
    #[cfg(feature = "visual-tests")]
    {
        key(h, VK_F10);
        pause(150);
    }
    mouse(h, WM_LBUTTONUP, 330, 476);
    click(h, 677, 586);
    click(h, 713, 586);
    click(h, 559, 638); // solid
    drag(h, &[(264, 360), (199, 334)]);
    click(h, 632, 638); // classic
    drag(h, &[(676, 473), (866, 513)]);
    click(h, 480, 638); // secure
    #[cfg(feature = "visual-tests")]
    {
        mouse(h, WM_MOUSEMOVE, 350, 412);
        key(h, VK_F10);
        pause(150);
    }
    click(h, 467, 37);
    key(h, VK_RETURN);
    pause(100);
    assert_eq!(find(SHOT, true), h);
    click(h, 390, 37);
    click(h, 520, 586);
    click(h, 512, 638);
    click(h, 854, 586);
    pause(320);
    assert!(find(SHOT, true).is_null());
    assert_eq!(OUTPUT.lock().unwrap().len(), 4);
    assert_eq!(
        OUTPUT.lock().unwrap().last(),
        Some(&(Action::Copy, 800, 460))
    );
    println!(
        "Five tools, all three mosaic modes, layered Escape, undo/redo and mode round-trip completed"
    );
    trigger();
    let h = wait(SHOT);
    click(h, 628, 37);
    drag(h, &[(100, 92), (660, 272)]);
    click(h, 595, 305);
    pause(950);
    click(h, 720, 584); // reselect
    pause(200);
    drag(h, &[(100, 92), (660, 272)]);
    click(h, 595, 305);
    pause(800);
    click(h, 810, 90); // retry on the same frozen crop
    pause(720);
    // Push the OCR result beyond the viewport. Click the first and last
    // visible rows after scrolling, then remove only the synthetic blank lines.
    for _ in 0..12 {
        key(h, VK_RETURN);
    }
    pause(200);
    wheel(h, 350, 400, 20);
    click(h, 166, 335);
    type_text(h, "新");
    wheel(h, 350, 400, -20);
    click(h, 166, 530);
    key(h, VK_END);
    type_text(h, "!");
    wheel(h, 350, 400, 20);
    click(h, 166, 335);
    key(h, VK_END);
    for _ in 0..12 {
        key(h, VK_DELETE);
    }
    pause(200);
    click(h, 798, 584);
    pause(1000);
    let text = TEXT.lock().unwrap();
    let s = String::from_utf16(
        &text
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    println!("OCR sink {s:?}");
    assert!(s.starts_with("新") && s.contains("北京") && s.contains("\r\n") && s.ends_with("!\0"));
    for mode in [467, 548, 467] {
        if find(SHOT, true).is_null() {
            trigger();
        }
        let h = wait(SHOT);
        if CALLS.load(Ordering::SeqCst) == 11 {
            drag(h, &[(318, 37), (519, 37), (608, 37)]);
            click(h, mode + 290, 37);
        } else {
            click(h, mode, 37);
        }
        drag(h, &[(140, 140), (500, 340)]);
        if mode == 548 {
            click(h, 250, 380);
            click(h, 336, 380);
            for x in [125, 235] {
                click(h, x, 436);
            }
            click(h, 380, 510);
            click(h, 385, 436);
            click(h, 432, 380);
        } else {
            let automatic = CALLS.load(Ordering::SeqCst) == 11;
            if automatic {
                click(h, 365, 373);
                key(wait(PANEL), VK_ESCAPE);
                assert_eq!(wait(SHOT), h);
                assert_eq!(OUTPUT.lock().unwrap().len(), 5);
                println!("Live cancellation returned to the selection without copying");
            }
            click(h, if automatic { 440 } else { 365 }, 373);
        }
        let panel = wait(PANEL);
        assert!(find(SHOT, true).is_null());
        if mode == 467 {
            let border = wait("DeskTwill · 长图边界");
            assert!(native::aligned(border, Rect::new(190, 190, 550, 390)));
            assert!(crate::capture::is_protected(border));
            assert_eq!(
                unsafe { SendMessageW(border, WM_NCHITTEST, 0, 0) },
                HTTRANSPARENT as isize
            );
        }
        pause(1200);
        if CALLS.load(Ordering::SeqCst) == 11 {
            click(panel, 195, 140); // switch to manual and back
            pause(180);
            click(panel, 195, 140);
            let start = Instant::now();
            while OBSERVED.load(Ordering::SeqCst) & 256 == 0 {
                assert!(
                    start.elapsed() < Duration::from_secs(6),
                    "automatic scroll did not stop"
                );
                pause(50);
            }
            println!(
                "Automatic scroll switched modes, stitched exact pixels and stopped at the bottom"
            );
            assert_eq!(OUTPUT.lock().unwrap().len(), 5);
            click(panel, 215, 27); // save PNG, then cancel the dialog
            let dialog = wait("另存截图");
            unsafe {
                PostMessageW(dialog, WM_CLOSE, 0, 0);
            }
            pause(260);
            assert_eq!(find(PANEL, true), panel);
            assert!(find(SHOT, true).is_null());
            click(panel, 274, 31); // first copy reports a busy clipboard
            pause(200);
            assert_eq!(AUTO_COPIES.load(Ordering::SeqCst), 1);
            assert_eq!(OUTPUT.lock().unwrap().len(), 5);
            assert_eq!(find(PANEL, true), panel);
            click(panel, 274, 31);
        } else {
            if mode == 548 {
                let border = wait("DeskTwill · 录制边界");
                assert!(native::aligned(border, Rect::new(190, 190, 550, 390)));
                assert!(!find("DeskTwill · 演示反馈", true).is_null());
                click(panel, 230, 31);
                pause(300);
                assert!(find("DeskTwill · 演示反馈", true).is_null());
                click(panel, 230, 31);
                pause(260);
                click(panel, 330, 73);
                pause(180);
                click(panel, 330, 73);
                pause(250);
                click(panel, 381, 73); // disable for rest of session
                pause(180);
                click(panel, 380, 72); // turn off key demonstration
                click(panel, 378, 25);
            } else {
                click(panel, 274, 31);
            }
        }
        if mode == 467 {
            pause(350);
            assert!(find(SHOT, false).is_null());
        } else {
            assert_eq!(wait(SHOT), h);
        }
        assert!(find(PANEL, true).is_null());
        assert!(find("DeskTwill · 演示反馈", false).is_null());
        assert!(find("DeskTwill · 录制边界", false).is_null());
        assert!(find("DeskTwill · 长图边界", false).is_null());
        match CALLS.load(Ordering::SeqCst) {
            9 => {
                assert_eq!(OUTPUT.lock().unwrap().len(), 5);
                assert_eq!(
                    OUTPUT.lock().unwrap().last(),
                    Some(&(Action::Copy, 360, 600))
                );
                println!("Manual scroll copied exact stitched pixels with a single click");
            }
            10 => {
                key(h, VK_SPACE);
                let started = Instant::now();
                while OBSERVED.load(Ordering::SeqCst) & 512 == 0 {
                    assert!(
                        started.elapsed() < Duration::from_secs(6),
                        "no decoded playback frame"
                    );
                    pause(40);
                }
                key(h, VK_SPACE);
                pause(160);
                drag(h, &[(250, 560), (385, 560), (506, 560)]);
                pause(400);
                click(h, 893, 622);
                let dialog = wait("保存录屏");
                unsafe {
                    PostMessageW(dialog, WM_CLOSE, 0, 0);
                }
                pause(300);
                assert!(find("保存录屏", true).is_null());
                key(h, VK_ESCAPE);
                pause(150);
                assert_eq!(find(SHOT, true), h);
                key(h, VK_ESCAPE);
                pause(100);
                key(h, VK_ESCAPE);
                println!("Video stopped, review dismissed, recording discarded");
            }
            11 => {
                assert_eq!(AUTO_COPIES.load(Ordering::SeqCst), 2);
                assert_eq!(OUTPUT.lock().unwrap().len(), 6);
                assert_eq!(
                    OUTPUT.lock().unwrap().last(),
                    Some(&(Action::Copy, 360, 600))
                );
                println!(
                    "Automatic scroll kept the full image after Save As cancellation and a failed copy"
                );
            }
            _ => unreachable!(),
        }
        pause(320);
        assert!(find(SHOT, true).is_null());
    }
    trigger();
    let h = wait(SHOT);
    click(h, 548, 37);
    drag(h, &[(140, 140), (500, 340)]);
    click(h, 432, 380);
    let panel = wait(PANEL);
    assert!(!find("DeskTwill · 录制边界", true).is_null());
    key(panel, VK_ESCAPE);
    assert_eq!(wait(SHOT), h);
    assert!(find("DeskTwill · 录制边界", false).is_null());
    key(h, VK_ESCAPE);
    pause(120);
    key(h, VK_ESCAPE);
    pause(150);
    assert_eq!(OBSERVED.load(Ordering::SeqCst), 63 | 64 | 128 | 256 | 512);
    println!(
        "Pause, resume, mute, unmute and disable confirmed. Repeated recording stopped with Escape and discarded after confirmation"
    );
    #[cfg(feature = "visual-tests")]
    for vk in [VK_F6, VK_F7, VK_F8, VK_F9] {
        key(h, vk);
        pause(330);
        key(h, VK_F10);
        pause(230);
    }
    key(h, VK_ESCAPE);
    pause(260);
    assert!(find(SHOT, true).is_null());
    assert_eq!(OUTPUT.lock().unwrap().len(), 6);
    trigger();
    let h = wait(SHOT);
    key(h, VK_F3);
    pause(90);
    drag(h, &[(140, 140), (500, 340)]);
    click(h, 430, 380);
    let panel = wait(PANEL);
    pause(760);
    assert!(find(SHOT, true).is_null());
    click(panel, 380, 24);
    assert_eq!(wait(SHOT), h);
    key(h, VK_ESCAPE);
    pause(140);
    key(h, VK_ESCAPE);
    pause(190);
    key(h, VK_F1);
    pause(120);
    mouse(h, WM_RBUTTONDOWN, 350, 250);
    mouse(h, WM_RBUTTONUP, 350, 250);
    drag(h, &[(80, 80), (560, 400)]);
    key(h, VK_RETURN);
    pause(340);
    assert_eq!(
        OUTPUT.lock().unwrap().last(),
        Some(&(Action::Copy, 480, 320))
    );
    assert!(find(SHOT, true).is_null());
    println!("Partial masked screenshot exported through the same UI sink");
    unsafe {
        assert_ne!(
            RegisterHotKey(std::ptr::null_mut(), 93, MOD_NOREPEAT, VK_ESCAPE as u32),
            0
        );
        UnregisterHotKey(std::ptr::null_mut(), 93);
    }
}

#[test]
#[ignore = "opens real GPUI windows using synthetic pixels, requires interactive Windows"]
fn gpui_synthetic_desktop() {
    let settings = tempfile::tempdir().unwrap();
    let path = settings.path().join("theme.txt");
    let driver = thread::spawn(move || {
        let result = std::panic::catch_unwind(|| exercise(&path));
        for title in [
            "保存录屏",
            "DeskTwill · 采集中",
            "另存截图",
            "DeskTwill · 截图",
            "DeskTwill",
        ] {
            let h = find(title, false);
            if !h.is_null() {
                unsafe {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                    if title == "DeskTwill" {
                        pause(250);
                        if result.is_ok() {
                            let dpi = GetDpiForWindow(h) as i32;
                            click(h, 238 * dpi / 96, 297 * dpi / 96);
                            pause(180);
                        }
                        key(h, VK_X);
                    }
                }
            }
        }
        result
    });
    launch(
        Services {
            capture: synthetic,
            recover,
            publish: sink,
            on_window: |_, _, _| Box::new(()),
        },
        Some(settings.path().to_owned()),
    );
    driver.join().unwrap().unwrap();
    let db = crate::store::Store::open(settings.path()).unwrap();
    assert_eq!(
        options::Options::load(&db).unwrap().closing,
        options::Closing::Exit
    );
    println!("Remembered exit and verified it after shutdown");
    #[cfg(feature = "visual-tests")]
    {
        crate::video::compare_demo();
        let preview = image::open(".local/previews/selection.png")
            .unwrap()
            .into_rgb8();
        let png = image::open(".local/previews/annotated.png")
            .unwrap()
            .into_rgb8();
        assert!(png.pixels().any(|p| p.0 == [0x2e, 0x76, 0xeb]));
        let mut mismatches = 0;
        for y in 3..457 {
            for x in 3..797 {
                mismatches +=
                    usize::from(preview.get_pixel(x + 100, y + 92) != png.get_pixel(x, y));
            }
        }
        println!("GPUI vs annotated PNG interior RGB mismatches: {mismatches}");
        assert_eq!(mismatches, 0);
    }
}
