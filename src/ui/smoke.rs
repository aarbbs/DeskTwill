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

#[cfg(feature = "visual-tests")]
pub(super) mod viewer_benchmark;
mod viewer_dialog;

static OBSERVED: AtomicU32 = AtomicU32::new(0);
pub(super) fn observed(bit: u32) {
    OBSERVED.fetch_or(bit, Ordering::SeqCst);
}
pub(super) static PICTURE_PID: AtomicU32 = AtomicU32::new(0);
pub(super) static VIEWER_WIDTH: AtomicU32 = AtomicU32::new(0);
static WELCOME_FRAMES: AtomicU32 = AtomicU32::new(0);
pub(super) fn welcome_frame(visible: bool) {
    WELCOME_FRAMES.fetch_or(if visible { 2 } else { 1 }, Ordering::SeqCst);
}
fn launcher_rect(h: HWND) -> (i32, i32, i32, i32) {
    let mut bounds = windows_sys::Win32::Foundation::RECT::default();
    assert_ne!(unsafe { GetWindowRect(h, &mut bounds) }, 0);
    (bounds.left, bounds.top, bounds.right, bounds.bottom)
}

fn client_size(h: HWND) -> (i32, i32) {
    let mut bounds = windows_sys::Win32::Foundation::RECT::default();
    assert_ne!(unsafe { GetClientRect(h, &mut bounds) }, 0);
    (bounds.right, bounds.bottom)
}

// The coordinate-driven scenarios need a stable client size. Account for
// the invisible Windows resize frame surrounding the client area.
fn resize_launcher(h: HWND, dpi: i32, width: u32, height: u32) {
    let (left, top, right, bottom) = launcher_rect(h);
    let (cw, ch) = client_size(h);
    let (width, height) = (width as i32 * dpi / 96, height as i32 * dpi / 96);
    let (work, _) = native::primary_workspace().unwrap();
    assert_ne!(
        unsafe {
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                work.x + 8,
                work.y + 8,
                width + right - left - cw,
                height + bottom - top - ch,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        },
        0
    );
    pause(180);
    assert_eq!(client_size(h), (width, height));
}

#[cfg(feature = "visual-tests")]
pub(super) fn assert_frame_size(w: &gpui::Window, frame: &image::RgbaImage) {
    let size = w.viewport_size();
    assert_eq!(
        frame.width(),
        (f32::from(size.width) * w.scale_factor()).round() as u32
    );
    assert_eq!(
        frame.height(),
        (f32::from(size.height) * w.scale_factor()).round() as u32
    );
}

static CALLS: AtomicU32 = AtomicU32::new(0);
pub(super) static TRAY_REQUESTED: AtomicBool = AtomicBool::new(false);
pub(super) static PRIVATE_VISIBLE: AtomicBool = AtomicBool::new(false);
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
    if (7..=13).contains(&n) || (19..=22).contains(&n) {
        let mut scene = sample::scene()?;
        if n == 13 {
            scene.scene.protected = vec![crate::frame::Restriction {
                hwnd: 1,
                visible: vec![Rect::new(190, 190, 550, 390)],
                app: Some("远山日记".into()),
            }];
            scene.bitmap.redact(&scene.scene);
        }
        if n == 8 || n == 19 {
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
    if image.width == 800 && CALLS.load(Ordering::SeqCst) == 22 {
        let snap = sample::scene()?;
        assert_eq!(
            image.bytes,
            snap.bitmap.crop(&snap.scene, sample::CARD)?.bytes
        );
    } else if image.width == 800 {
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
        if (pid != std::process::id() && pid != PICTURE_PID.load(Ordering::SeqCst))
            || (q.visible && IsWindowVisible(h) == 0)
        {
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
fn current_width() -> u32 {
    let h = find(desktop::pictures::TITLE, true);
    if h.is_null() {
        return VIEWER_WIDTH.load(Ordering::SeqCst);
    }
    unsafe { GetPropW(h, windows_sys::w!("DeskTwill.Test.Width")) as usize as u32 }
}
fn wait_picture(width: u32) {
    for _ in 0..100 {
        if current_width() == width {
            return;
        }
        pause(40);
    }
    panic!("Expected image {width}px, got {}px", current_width());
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
        // Allow the isolated desktop to paint the new controls before the next tap.
        pause(220);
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
    tap(610, 220); // Home opens a fresh note, ready for input.
    pause(220);
    assert_eq!(launcher_rect(h), bounds);
    type_text(h, "周五的分享会");
    key(h, VK_RETURN);
    pause(80);
    type_text(h, "整理截图，补上操作说明。");
    pause(900);
    let notes = db.index(Filter::Notes, "").unwrap();
    assert_eq!(notes.len(), 1);
    let id = notes[0].id;
    assert_eq!(
        db.note(id).unwrap(),
        "周五的分享会\n整理截图，补上操作说明。"
    );
    preview();
    tap(802, 94);
    preview();
    tap(120, 94);
    tap(36, 507);
    tap(36, 230); // Leave settings via the rail, preserving the selected draft.
    assert_eq!(launcher_rect(h), bounds);
    tap(699, 153);
    assert!(db.index(Filter::Notes, "").unwrap()[0].pinned);
    tap(815, 153);
    preview();
    tap(36, 296);
    assert_eq!(launcher_rect(h), bounds);
    tap(704, 94);
    assert!(db.recording().unwrap().is_none());
    preview();
    tap(578, 348);
    let generation = db.recording().unwrap().expect("explicit opt-in");
    // Only synthetic values and the test clipboard sink are used here.
    let contact = "sample@example.org";
    db.record(generation, Clip::Text("another@example.org".into()))
        .unwrap();
    let second_id = db.index(Filter::Private, "").unwrap()[0].id;
    db.record(generation, Clip::Text(contact.into())).unwrap();
    let private_id = db.index(Filter::Private, "").unwrap()[0].id;
    tap(321, 182);
    pause(220);
    preview();
    #[cfg(feature = "visual-tests")]
    assert!(std::path::Path::new(".local/previews/clip-private.png").is_file());
    let visible = || PRIVATE_VISIBLE.load(Ordering::SeqCst);
    assert!(!visible());
    tap(616, 385);
    type_text(h, "work");
    key(h, VK_RETURN);
    pause(250);
    assert!(db.guard(private_id).unwrap().unwrap().has_account);
    assert!(!visible());
    tap(719, 153);
    assert!(visible());
    key(h, VK_DOWN);
    pause(170);
    assert!(!visible());
    key(h, VK_UP);
    pause(170);
    assert!(!visible());
    for (message, reason) in [
        (WM_WTSSESSION_CHANGE, 7),
        (WM_POWERBROADCAST, PBT_APMSUSPEND),
    ] {
        tap(719, 153);
        assert!(visible());
        unsafe {
            PostMessageW(h, message, reason as usize, 0);
        }
        pause(180);
        assert!(!visible());
    }
    tap(719, 153);
    assert!(visible());
    pause(10200);
    assert!(!visible());
    tap(811, 153);
    assert_eq!(
        crate::clipboard::COPIED_TEXT
            .lock()
            .unwrap()
            .take()
            .as_deref(),
        Some(contact)
    );
    db.delete(false, private_id).unwrap();
    db.delete(false, second_id).unwrap();
    println!("Masked history preview used the protected copy path");
    db.record(generation, Clip::Text("会议室 3A  ·  下午两点".into()))
        .unwrap();
    db.record(generation, Clip::Image(sample::itinerary().unwrap()))
        .unwrap();
    db.record(
        generation,
        Clip::Text("出行清单：车票、相机、充电器".into()),
    )
    .unwrap();
    tap(120, 182);
    pause(200);
    key(h, VK_ESCAPE);
    pause(180);
    preview();
    tap(152, 286);
    pause(200);
    preview();
    #[cfg(feature = "visual-tests")]
    assert!(std::path::Path::new(".local/previews/clip-preview.png").is_file());
    let before = db.index(Filter::All, "").unwrap();
    tap(819, 153); // Reuse the image and keep its preview selected.
    pause(180);
    let after = db.index(Filter::All, "").unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after[0].id, before[1].id);
    tap(153, 286);
    pause(200);
    tap(811, 153); // Reuse the text that is now second.
    pause(180);
    let after = db.index(Filter::All, "").unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after[0].id, before[0].id);
    assert_eq!(
        crate::clipboard::COPIED_TEXT
            .lock()
            .unwrap()
            .take()
            .as_deref(),
        Some("出行清单：车票、相机、充电器")
    );
    // A preview supports selection, but never accepts editing or writes to the system clipboard.
    tap(153, 231);
    pause(200);
    // In the 96-DPI fixture the three insertion stops are 出行|清|单|：.
    let mut excerpt_drag = [(430, 218), (445, 218), (460, 218)];
    drag(h, &excerpt_drag);
    type_text(h, "不可改");
    preview();
    tap(811, 153);
    assert_eq!(
        crate::clipboard::COPIED_TEXT
            .lock()
            .unwrap()
            .take()
            .as_deref(),
        Some("清单")
    );
    assert!(
        matches!(db.clip(db.index(Filter::All, "").unwrap()[0].id).unwrap(), Clip::Text(v) if v == "出行清单：车票、相机、充电器")
    );
    key(h, VK_ESCAPE);
    pause(120);
    // A backwards drag also limits "转为便签" to the selection.
    excerpt_drag.reverse();
    drag(h, &excerpt_drag);
    tap(675, 153);
    pause(180);
    let excerpt = db.index(Filter::Notes, "清单").unwrap();
    assert_eq!(excerpt.len(), 1);
    assert_eq!(db.note(excerpt[0].id).unwrap(), "清单");
    tap(36, 296);
    pause(180);
    println!("Read-only history preview copied and converted only the selected characters");
    // Select a non-leading search hit by keyboard, then convert it.
    tap(176, 142);
    type_text(h, "会议室");
    pause(350);
    key(h, VK_RETURN);
    pause(320);
    tap(713, 153);
    key(h, VK_ESCAPE);
    pause(160);
    let saved = db.index(Filter::Notes, "").unwrap();
    assert_eq!(saved.len(), 3);
    assert!(db.note(saved[1].id).unwrap().starts_with("会议室"));
    tap(36, 296);
    pause(180);
    assert_eq!(launcher_rect(h), bounds);
    // Each click is sent once. Wait for its observable result rather than
    // assuming the UI and SQLite commit finish in the same frame.
    let recording = |enabled| {
        for _ in 0..50 {
            let value = db.recording().unwrap();
            if value.is_some() == enabled {
                return value;
            }
            pause(40);
        }
        panic!("history recording did not reach enabled={enabled}");
    };
    tap(704, 94);
    assert!(recording(false).is_none());
    tap(704, 94);
    preview();
    tap(578, 348);
    let generation = recording(true).expect("history re-enabled after confirmation");
    tap(36, 444);
    tap(812, 334); // Disable the history plugin while recording.
    assert!(!options::Options::load(&db).unwrap().plugins["clipboard"]);
    assert!(db.recording().unwrap().is_none());
    assert!(!db.record(generation, Clip::Text("late".into())).unwrap());
    tap(812, 334);
    assert!(options::Options::load(&db).unwrap().plugins["clipboard"]);
    assert!(db.recording().unwrap().is_none());
    tap(747, 334);
    assert_eq!(db.index(Filter::All, "").unwrap().len(), 3);
    tap(802, 94);
    preview();
    tap(390, 247);
    assert_eq!(db.limit().unwrap(), 500);
    tap(473, 247);
    assert_eq!(db.limit().unwrap(), 1000);
    let custom_limit = || {
        tap(741, 247);
        key(h, VK_END);
        for _ in 0..5 {
            key(h, VK_BACK);
        }
        type_text(h, "24");
        key(h, VK_RETURN);
        pause(220);
    };
    // A reduction below the number of records must wait for confirmation.
    db.set_recording(true).unwrap();
    let g = db.recording().unwrap().unwrap();
    for i in 0..24 {
        db.record(g, Clip::Text(format!("临时记录 {i}"))).unwrap();
    }
    db.set_recording(false).unwrap();
    custom_limit();
    assert_eq!(db.limit().unwrap(), 1000);
    key(h, VK_ESCAPE);
    pause(140);
    assert_eq!(db.index(Filter::All, "").unwrap().len(), 27);
    custom_limit();
    preview();
    tap(578, 334);
    assert_eq!(db.limit().unwrap(), 24);
    assert_eq!(db.index(Filter::All, "").unwrap().len(), 25);
    tap(473, 247);
    key(h, VK_ESCAPE);
    pause(150);
    println!("History limit changes requested confirmation only before trimming actual records");
    tap(304, 508);
    key(h, VK_ESCAPE);
    pause(160);
    assert_eq!(db.index(Filter::All, "").unwrap().len(), 25);
    tap(304, 508);
    tap(578, 334);
    assert_eq!(db.index(Filter::All, "").unwrap().len(), 0);
    assert_eq!(db.index(Filter::Notes, "").unwrap().len(), 3);
    // A full list is navigable without paging. Editing the final item verifies
    // that after scrolling the visible row maps back to the correct record.
    for n in 0..47 {
        let title = [
            "整理分享会的演示稿",
            "确认周末出发时间",
            "预订会议室",
            "演示录屏检查",
            "收集参会反馈",
            "打印行程单",
        ][n % 6];
        db.save_note(None, &format!("{title}\n第 {} 次记录", n + 1))
            .unwrap();
    }
    let last = db.index(Filter::Notes, "").unwrap().last().unwrap().id;
    let original = db.note(last).unwrap();
    tap(36, 230);
    wheel(h, 190, 265, -100);
    tap(170, 451);
    tap(815, 153); // An unchanged note must stay selected when Finish is pressed.
    preview();
    type_text(h, "误触");
    key(h, VK_DELETE);
    tap(405, 220);
    type_text(h, "已核对");
    pause(850);
    assert_eq!(db.note(last).unwrap(), format!("已核对{original}"));
    println!("Scrolled to and edited the last of 50 notes");
    tap(36, 95);
    pause(250);
    assert_eq!(launcher_rect(h), bounds);
    println!("Capture, notes and clipboard have identical window bounds");
    println!(
        "Local notes, autosave, pinning, opt-in, conversion, pause and clear verified with synthetic data"
    );
}

#[cfg(feature = "visual-tests")]
fn settings_frame(name: &str) -> image::RgbaImage {
    image::open(format!(".local/previews/settings-{name}.png"))
        .unwrap()
        .into_rgba8()
}

#[cfg(feature = "visual-tests")]
fn assert_local_change(before: &image::RgbaImage, after: &image::RgbaImage, regions: &[[u32; 4]]) {
    assert_eq!(before.dimensions(), after.dimensions());
    let mut changes = 0;
    for (x, y, color) in before.enumerate_pixels() {
        if color != after.get_pixel(x, y) {
            let x = x * super::MAIN_WIDTH / before.width();
            let y = y * super::MAIN_HEIGHT / before.height();
            assert!(
                regions
                    .iter()
                    .any(|&[l, t, r, b]| (l..r).contains(&x) && (t..b).contains(&y)),
                "unrelated setting changed at {x}, {y}"
            );
            changes += 1;
        }
    }
    assert!(changes > 100, "missing visible feedback");
}

fn exercise(theme_path: &std::path::Path) {
    const MAIN: &str = "DeskTwill";
    const SHOT: &str = "DeskTwill · 截图";
    let h = wait(MAIN);
    let dpi = unsafe { GetDpiForWindow(h) } as i32;
    println!("GPUI launcher at {dpi} dpi");
    let (work, scale) = native::primary_workspace().unwrap();
    let expected = launcher_bounds(work, scale).size;
    let (cw, ch) = client_size(h);
    println!("Initial client size {cw} x {ch}, expected {expected:?} logical pixels");
    assert!((cw as f32 - f32::from(expected.width) * dpi as f32 / 96.).abs() <= 2.);
    assert!((ch as f32 - f32::from(expected.height) * dpi as f32 / 96.).abs() <= 2.);
    let style = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32;
    assert_eq!(
        style & (WS_THICKFRAME | WS_MAXIMIZEBOX),
        WS_THICKFRAME | WS_MAXIMIZEBOX
    );
    resize_launcher(h, dpi, MAIN_WIDTH, MAIN_HEIGHT);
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
    press(36, 507);
    assert!(
        !theme_path.exists(),
        "welcome must block background controls"
    );
    press(520, 330);
    press(591, 454);
    pause(130);
    let db = crate::store::Store::open(theme_path.parent().unwrap()).unwrap();
    let prefs = || options::Options::load(&db).unwrap();
    assert!(prefs().onboarded);
    assert!(db.recording().unwrap().is_none());
    assert_eq!(db.limit().unwrap(), 1000);
    println!("Welcome accepted with no automatic opt-in");
    press(813, 30);
    assert_ne!(unsafe { IsZoomed(h) }, 0);
    press(client_size(h).0 * 96 / dpi - 67, 30);
    assert_eq!(unsafe { IsZoomed(h) }, 0);
    assert_eq!(launcher_rect(h), bounds);
    for (width, height) in [(800, 480), (1152, 748)] {
        resize_launcher(h, dpi, width, height);
        #[cfg(feature = "visual-tests")]
        preview();
    }
    resize_launcher(h, dpi, MAIN_WIDTH, MAIN_HEIGHT);
    println!("Verified adaptive launch size, maximize, restore and manual resize");
    press(36, 164);
    let calls = CALLS.load(Ordering::SeqCst);
    press(283, 318);
    preview();
    key(h, VK_RETURN);
    let timer = wait(TIMER);
    assert!(find(MAIN, true).is_null());
    assert_ne!(unsafe { GetForegroundWindow() }, timer);
    trigger();
    pause(140);
    unsafe {
        assert_ne!(PostMessageW(timer, WM_HOTKEY, native::ESC_ID, 0), 0);
    }
    wait(MAIN);
    assert!(find(TIMER, true).is_null());
    assert_eq!(CALLS.load(Ordering::SeqCst), calls);

    println!("Esc cancelled the countdown without taking a frame");

    // Even without a free Esc hotkey, the non-activating window must accept clicks.
    unsafe {
        assert_ne!(
            RegisterHotKey(std::ptr::null_mut(), 92, MOD_NOREPEAT, VK_ESCAPE as u32),
            0
        );
    }
    press(333, 318);
    key(h, VK_RETURN);
    let timer = wait(TIMER);
    let scale = unsafe { GetDpiForWindow(timer) } as i32;
    println!(
        "Countdown client size {:?} at {scale} DPI",
        client_size(timer)
    );
    #[cfg(feature = "visual-tests")]
    {
        key(timer, VK_F10);
        pause(180);
    }
    click(timer, 207 * scale / 96, 26 * scale / 96);
    wait(MAIN);
    unsafe { UnregisterHotKey(std::ptr::null_mut(), 92) };
    assert_eq!(CALLS.load(Ordering::SeqCst), calls);

    println!("Mouse cancellation worked while another window owned Esc");
    press(36, 95);
    press(43, 564);
    preview();
    key(h, VK_ESCAPE);
    pause(150);
    for (x, expected) in [(742, "light"), (810, "dark"), (673, "system")] {
        press(36, 507);
        assert!(find("DeskTwill · 设置", false).is_null());
        assert_eq!(launcher_rect(h), bounds);
        preview();
        press(x, 186);
        assert_eq!(std::fs::read_to_string(theme_path).unwrap(), expected);
        press(36, 95);
        assert_eq!(launcher_rect(h), bounds);
        preview();
        if expected == "light" {
            press(36, 444);
            assert_eq!(launcher_rect(h), bounds);
            preview();
            assert!(prefs().plugin_seen.is_empty());
            press(36, 95);
            press(596, 92); // Home announcements lead to the market list.
            assert!(prefs().plugin_seen.is_empty());
            press(672, 334); // Open the clipboard release notes on the third row.
            preview();
            assert_eq!(prefs().plugin_seen.len(), 1);
            assert!(prefs().plugin_seen.contains_key("clipboard"));
            assert_eq!(prefs().plugins.len(), 4);
            assert!(db.recording().unwrap().is_none());
            key(h, VK_ESCAPE);
            pause(180);
            press(36, 507);
            key(h, VK_ESCAPE);
            pause(180);
            press(36, 95);
            assert!(prefs().sidebar_order.is_empty());
            assert_eq!(prefs().plugins.values().filter(|&&on| on).count(), 4);
            assert!(!prefs().viewer_defaults_seen);
            press(36, 444);
            assert!(prefs().plugins["viewer"]);
            press(747, 420);
            preview();
            press(718, 158);
            assert!(prefs().viewer_defaults_seen);
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("01 远山.svg");
            let parent = h;
            let started = Instant::now();
            press(784, 162);
            let photo = wait(desktop::pictures::TITLE);
            println!(
                "Independent viewer visible after {:?} including test driver pauses",
                started.elapsed()
            );
            let pid = PICTURE_PID.load(Ordering::SeqCst);
            assert_ne!(pid, std::process::id());
            assert!(desktop::pictures::owns(photo as usize, pid));
            resize_launcher(photo, dpi, MAIN_WIDTH, MAIN_HEIGHT);
            pause(180);
            {
                let h = photo;
                let press = |x, y| {
                    click(h, x * dpi / 96, y * dpi / 96);
                    pause(180);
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
                preview();
                viewer_dialog::exercise(h, dpi);
                std::fs::write(&path, include_bytes!("sample/landscape.svg")).unwrap();
                std::fs::write(
                    dir.path().join("02 图标.svg"),
                    include_bytes!("../../assets/mark.svg"),
                )
                .unwrap();
                assert!(desktop::send_image(parent, &path));
                wait_picture(1200);
                preview();
                key(h, VK_RIGHT);
                wait_picture(128);
                key(h, VK_LEFT);
                wait_picture(1200);
                press(537, 94);
                press(809, 94);
                assert!(
                    find("保存图片副本", true).is_null(),
                    "unchanged edits cannot be saved"
                );
                drag(
                    h,
                    &[
                        (130 * dpi / 96, 232 * dpi / 96),
                        (510 * dpi / 96, 426 * dpi / 96),
                    ],
                );
                press(710, 307);
                drag(
                    h,
                    &[
                        (740 * dpi / 96, 370 * dpi / 96),
                        (751 * dpi / 96, 370 * dpi / 96),
                    ],
                );
                preview();
                #[cfg(feature = "visual-tests")]
                {
                    resize_launcher(h, dpi, 800, 480);
                    preview();
                    resize_launcher(h, dpi, MAIN_WIDTH, MAIN_HEIGHT);
                }
                viewer_dialog::convert(parent, dpi, &path, &dir.path().join("转换结果.webp"));
                // Switching the launcher to Home must not change the child's picture or edit.
                click(parent, 36 * dpi / 96, 95 * dpi / 96);
                pause(180);
                assert!(desktop::pictures::owns(photo as usize, pid));
                wait_picture(1200);
                click(parent, 36 * dpi / 96, 444 * dpi / 96);
                pause(200);
                click(parent, 812 * dpi / 96, 420 * dpi / 96);
                pause(300);
                key(h, VK_ESCAPE);
                pause(200);
                assert!(prefs().plugins["viewer"]);
                assert!(desktop::pictures::owns(photo as usize, pid));
                assert!(desktop::send_image(parent, &dir.path().join("02 图标.svg")));
                pause(200);
                key(h, VK_ESCAPE);
                pause(160);
                wait_picture(1200);
                let copy = dir.path().join("03 远山副本.png");
                viewer_dialog::save(h, dpi, &copy);
                let (cw, ch) = image::image_dimensions(&copy).unwrap();
                assert!(
                    (800..900).contains(&cw) && (380..470).contains(&ch),
                    "unexpected crop {cw}x{ch}"
                );
                assert_eq!(
                    std::fs::read(&path).unwrap(),
                    include_bytes!("sample/landscape.svg")
                );
                wait_picture(cw);
                println!(
                    "Saved and reopened a {cw} x {ch} PNG copy after crop, adjustments and cancellation"
                );
                assert!(desktop::send_image(parent, &path));
                wait_picture(1200);
                key(h, VK_R);
                wait_picture(600);
                key(h, VK_1);
                pause(100);
                key(h, VK_0);
                pause(100);
            }
            press(36, 444);
            press(812, 420);
            for _ in 0..60 {
                if !prefs().plugins["viewer"] {
                    break;
                }
                pause(50);
            }
            assert!(!desktop::pictures::owns(photo as usize, pid));
            assert!(!prefs().plugins["viewer"]);
            assert!(desktop::send_image(h, &path));
            pause(180);
            assert!(!prefs().plugins["viewer"]);
            wait_picture(0);
            press(36, 95);
            println!("Viewer opens Unicode names, navigates and stays off after a shell request");
        }
    }
    press(36, 507);
    for y in [146, 186, 226] {
        press(146, y);
        preview();
        if y == 146 {
            press(712, 341);
            assert_eq!(prefs().closing, options::Closing::Tray);
            press(624, 341);
            assert_eq!(prefs().closing, options::Closing::Ask);
        }
    }
    assert!(prefs().auto_check && prefs().notify_update && prefs().show_changes);
    press(812, 348);
    press(812, 407);
    assert!(!prefs().notify_update && !prefs().show_changes);
    press(812, 348);
    press(812, 407);
    press(810, 467);
    assert!(prefs().channel == updates::Channel::Beta);
    press(746, 467);
    assert!(prefs().channel == updates::Channel::Stable);
    press(803, 94);
    preview();
    press(410, 393);
    type_text(h, "127.0.0.1:7890");
    key(h, VK_RETURN);
    pause(180);
    assert_eq!(prefs().network.proxy, "http://127.0.0.1:7890");
    #[cfg(feature = "visual-tests")]
    let before_toggle = {
        preview();
        settings_frame("network")
    };
    press(817, 458);
    assert!(prefs().manual_only);
    #[cfg(feature = "visual-tests")]
    {
        preview();
        // The switch and the connection status in the footer change together.
        assert_local_change(
            &before_toggle,
            &settings_frame("network"),
            &[[780, 434, 850, 484], [740, 548, 880, 580]],
        );
    }
    press(817, 458);
    assert!(!prefs().manual_only);
    preview();
    press(146, 146);
    press(36, 164);
    press(802, 94);
    preview();
    assert!(!prefs().capture.auto_crop);
    press(822, 250);
    assert!(prefs().capture.auto_crop);
    press(822, 250);
    assert!(!prefs().capture.auto_crop);
    press(822, 368);
    assert!(prefs().capture.pointer);
    press(822, 368);
    assert!(!prefs().capture.pointer);
    press(146, 186);
    preview();
    press(823, 278);
    key(h, VK_F6);
    pause(160);
    assert_eq!(prefs().keys[1], "F6");
    press(823, 278);
    key(h, VK_F2);
    pause(160);
    assert_eq!(prefs().keys[1], "F2");
    press(36, 292);
    press(802, 94);
    preview();
    assert_eq!(db.limit().unwrap(), 1000);
    #[cfg(feature = "visual-tests")]
    let normal = settings_frame("privacy");
    #[cfg(feature = "visual-tests")]
    {
        mouse(h, WM_MOUSEMOVE, 556 * dpi / 96, 247 * dpi / 96);
        key(h, VK_F9);
        pause(180);
        let hover = settings_frame("privacy-hover");
        assert_local_change(&normal, &hover, &[[510, 224, 605, 269]]);
    }
    press(556, 348);
    preview();
    #[cfg(feature = "visual-tests")]
    assert_local_change(&normal, &settings_frame("privacy"), &[[250, 282, 862, 378]]);
    let images = db.category_usage(true).unwrap();
    assert_eq!(images.limit, 200);
    assert_eq!(db.limit().unwrap(), 1000);
    press(473, 348);
    press(639, 247);
    assert_eq!(db.limit().unwrap(), 5000);
    press(741, 247);
    type_text(h, "7654");
    press(741, 348);
    type_text(h, "87");
    press(820, 348);
    assert_eq!(db.category_usage(true).unwrap().limit, 87);
    assert_eq!(
        db.limit().unwrap(),
        5000,
        "the text draft should stay pending"
    );
    press(741, 247);
    key(h, VK_RETURN);
    pause(220);
    assert_eq!(db.limit().unwrap(), 7654);
    press(473, 247);
    press(473, 348);
    assert_eq!(db.limit().unwrap(), 1000);
    assert_eq!(db.category_usage(true).unwrap().limit, 100);
    preview();
    key(h, VK_ESCAPE);
    pause(220);
    assert_eq!(launcher_rect(h), bounds);
    press(850, 30);
    preview();
    press(36, 507);
    key(h, VK_TAB);
    pause(100);
    key(h, VK_SPACE);
    pause(120);
    key(h, VK_ESCAPE);
    pause(160);
    assert_eq!(prefs().closing, options::Closing::Ask);
    drop(db);
    press(36, 164);
    preview();
    #[cfg(feature = "visual-tests")]
    {
        for (width, height) in [(800, 480), (1280, 864)] {
            resize_launcher(h, dpi, width, height);
            preview();
        }
        resize_launcher(h, dpi, MAIN_WIDTH, MAIN_HEIGHT);
    }
    press(815, 510);
    preview();
    #[cfg(feature = "visual-tests")]
    assert!(std::path::Path::new(".local/previews/shortcuts.png").is_file());
    key(h, VK_ESCAPE);
    pause(250);
    press(36, 507);
    press(815, 186);
    key(h, VK_ESCAPE);
    pause(200);
    assert_eq!(std::fs::read_to_string(theme_path).unwrap(), "dark");
    assert_eq!(CALLS.load(Ordering::SeqCst), 0);
    println!("Host and plugin settings, return, theme, shortcuts and preferences verified");
    press(36, 95);
    exercise_library(h, dpi, theme_path.parent().unwrap());
    let db = crate::store::Store::open(theme_path.parent().unwrap()).unwrap();
    let prefs = || options::Options::load(&db).unwrap();
    press(220, 146);
    type_text(h, "录屏");
    preview();
    key(h, VK_RETURN);
    pause(180);
    press(802, 94); // Search opened capture, so settings should belong to it.
    press(822, 368);
    assert!(prefs().capture.pointer);
    press(822, 368);
    key(h, VK_ESCAPE);
    pause(150);
    press(36, 95);
    press(810, 92);
    preview();
    // The item follows the pointer, but cancelling before release must never write preferences.
    let previous = prefs().sidebar_order;
    mouse(h, WM_MOUSEMOVE, 285, 226);
    mouse(h, WM_LBUTTONDOWN, 285, 226);
    unsafe {
        PostMessageW(h, WM_MOUSEMOVE, 1, 285 | (332 << 16));
    }
    pause(300);
    #[cfg(feature = "visual-tests")]
    {
        key(h, VK_F10);
        pause(180);
    }
    key(h, VK_ESCAPE);
    pause(130);
    mouse(h, WM_LBUTTONUP, 285, 332);
    pause(300);
    assert_eq!(prefs().sidebar_order, previous);
    press(810, 290);
    assert!(prefs().sidebar_hidden.contains("notes"));
    pause(180);
    press(810, 354);
    assert_eq!(prefs().sidebar_order[1], "notes");
    assert!(prefs().sidebar_hidden.is_empty());
    pause(180);
    press(708, 290);
    assert_eq!(prefs().sidebar_order[0], "notes");
    pause(180);
    press(738, 226);
    assert_eq!(prefs().sidebar_order[0], "capture");
    pause(180);
    drag(h, &[(285, 290), (285, 261), (285, 234), (285, 226)]);
    pause(300);
    assert_eq!(prefs().sidebar_order[0], "notes");
    drag(h, &[(285, 226), (285, 270), (285, 290)]);
    pause(300);
    assert_eq!(prefs().sidebar_order[0], "capture");
    key(h, VK_ESCAPE);
    pause(180);
    press(36, 444);
    let notes = || db.index(crate::store::Filter::Notes, "").unwrap().len();
    let count = notes();
    assert!(count > 0);
    press(812, 248); // Turn off notes while preserving the stored content.
    assert!(!prefs().plugins["notes"]);
    assert_eq!(notes(), count);
    press(812, 248);
    assert!(prefs().plugins["notes"]);
    assert_eq!(notes(), count);
    let history = db.plugin_history("clipboard").unwrap();
    assert_eq!(history.len(), 1);
    press(812, 334);
    assert!(!prefs().plugins["clipboard"]);
    assert_eq!(db.plugin_history("clipboard").unwrap(), history);
    press(812, 334);
    assert!(prefs().plugins["clipboard"]);
    assert!(db.recording().unwrap().is_none());
    assert_eq!(db.plugin_history("clipboard").unwrap(), history);
    press(36, 95);
    println!("Local plugin search, ordering, switches and data retention verified");
    assert_eq!(clipboard, unsafe { GetClipboardSequenceNumber() });
    press(36, 164);
    preview();
    click(h, 165 * dpi / 96, 239 * dpi / 96);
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
    press(36, 507);
    press(146, 146);
    press(742, 186);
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
    let bar_end = 560.max(582 * dpi / 96);
    click(overlay, bar_end - 102 * dpi / 96, y);
    let dialog = wait("另存截图");
    unsafe {
        PostMessageW(dialog, WM_CLOSE, 0, 0);
    }
    pause(260);
    assert!(find("另存截图", true).is_null());
    assert_eq!(find(SHOT, true), overlay);
    assert_eq!(OUTPUT.lock().unwrap().len(), 2);
    click(overlay, bar_end - 44 * dpi / 96, y);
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
    click(overlay, bar_end - 138 * dpi / 96, 350 + 35 * dpi / 96);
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
    trigger();
    let shot = wait(SHOT);
    key(shot, VK_F4);
    pause(100);
    drag(shot, &[(100, 92), (660, 272)]);
    click(shot, 595, 305);
    pause(800);
    click(shot, 904, 62);
    pause(200);
    assert!(
        find(SHOT, true).is_null(),
        "OCR close button must exit the overlay"
    );
    wait(MAIN);
    press(36, 164);
    let crop = |expected, edit: fn(HWND)| {
        trigger();
        let shot = wait(SHOT);
        drag(shot, &[(55, 63), (945, 562)]);
        pause(120);
        edit(shot);
        key(shot, VK_RETURN);
        wait(MAIN);
        assert_eq!(OUTPUT.lock().unwrap().last(), Some(&expected));
    };
    crop((Action::Copy, 797, 459), |shot| {
        key(shot, VK_I);
        pause(140);
        drag(shot, &[(900, 552), (897, 551)]);
    });
    crop((Action::Copy, 890, 499), |shot| {
        click(shot, 463, 596); // Smart crop on the untrimmed area.
        pause(120);
        key(shot, VK_RIGHT);
        key(shot, VK_I); // Restore even after a nudge.
    });
    press(802, 94);
    press(822, 250);
    assert!(prefs().capture.auto_crop);
    key(h, VK_ESCAPE);
    pause(180);
    crop((Action::Copy, 800, 460), |_| {});
    println!("Smart crop: shortcut, resize, toolbar, restore and automatic pixels verified");
    assert_eq!(clipboard, unsafe { GetClipboardSequenceNumber() });
    // Run last so the extra request does not change any numbered synthetic scene.
    press(632, 318);
    assert!(!prefs().capture.double);
    press(632, 318);
    assert!(prefs().capture.double);
    press(791, 318);
    assert!(!prefs().capture.auto_crop);

    const TIMER: &str = "DeskTwill · 截图倒计时";
    let calls = CALLS.load(Ordering::SeqCst);
    let outputs = OUTPUT.lock().unwrap().len();
    press(283, 318);
    let started = Instant::now();
    press(370, 239);
    wait(TIMER);
    pause(500);
    assert_eq!(CALLS.load(Ordering::SeqCst), calls);
    let full = wait(SHOT);
    assert!(started.elapsed() >= Duration::from_secs(3));
    assert!(find(TIMER, true).is_null());
    assert_eq!(CALLS.load(Ordering::SeqCst), calls + 1);
    assert_eq!(OUTPUT.lock().unwrap().len(), outputs);
    key(full, VK_RETURN);
    wait(MAIN);
    assert_eq!(
        OUTPUT.lock().unwrap().last(),
        Some(&(Action::Copy, 900, 560))
    );
    let started = Instant::now();
    key(h, VK_RETURN);
    let immediate = wait(SHOT);
    assert!(started.elapsed() < Duration::from_secs(3));
    key(immediate, VK_ESCAPE);
    wait(MAIN);
    assert_eq!(clipboard, unsafe { GetClipboardSequenceNumber() });
    println!(
        "Capture controls, cancellation before freeze and one-shot delayed monitor selection passed"
    );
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
        unsafe {
            assert_ne!(
                PostMessageW(h, WM_MOUSEMOVE, 1, (x | (y << 16)) as isize),
                0
            );
        }
        pause(40);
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
fn configure_video(h: HWND) {
    // Mic, pointer, click halo and shortcut display are one click each.
    for x in [119, 161, 203, 245] {
        click(h, x, 380);
    }
    click(h, 348, 380); // Frame rate drawer
    click(h, 438, 428); // 60 fps
    click(h, 286, 380); // Effect styles and rehearsal
    click(h, 432, 380);
}

fn exercise_panel(panel: HWND) {
    let border = wait("DeskTwill · 录制边界");
    assert!(native::aligned(border, Rect::new(190, 190, 550, 390)));
    assert!(!find("DeskTwill · 演示反馈", true).is_null());
    click(panel, 194, 31);
    pause(300);
    assert!(find("DeskTwill · 演示反馈", true).is_null());
    click(panel, 194, 31);
    pause(260);
    click(panel, 30, 73);
    pause(180);
    click(panel, 30, 73);
    pause(250);
    click(panel, 318, 73); // disable for rest of session
    pause(180);
    click(panel, 380, 72); // turn off key demonstration
    click(panel, 343, 25);
}

fn exercise_review(h: HWND) {
    const SHOT: &str = "DeskTwill · 截图";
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
    click(h, 782, 622); // Choose MKV before opening the native dialog.
    pause(120);
    click(h, 893, 622);
    let dialog = wait("保存录屏");
    unsafe {
        PostMessageW(dialog, WM_CLOSE, 0, 0);
    }
    pause(300);
    assert!(find("保存录屏", true).is_null());
    click(h, 940, 56); // Closing asks first, keeping the MP4 available.
    pause(150);
    assert_eq!(find(SHOT, true), h);
    click(h, 940, 56);
    println!("Video stopped, review dismissed, recording discarded");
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
    #[cfg(feature = "visual-tests")]
    {
        // Same annotations as the final preview, with the loupe on the opposite side.
        mouse(h, WM_MOUSEMOVE, 145, 145);
        key(h, VK_F);
        pause(120);
        key(h, VK_F10);
        pause(150);
    }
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
    click(h, 500, 205); // enlarge the entire crop
    key(h, VK_ESCAPE);
    pause(150);
    click(h, 775, 615); // reselect
    pause(200);
    drag(h, &[(100, 92), (660, 272)]);
    click(h, 595, 305);
    pause(800);
    click(h, 844, 62); // retry on the same frozen crop
    pause(720);
    #[cfg(feature = "visual-tests")]
    {
        key(h, VK_F10);
        pause(120);
    }
    #[cfg(feature = "visual-tests")]
    assert_ne!(
        OBSERVED.fetch_and(!16384, Ordering::SeqCst) & 16384,
        0,
        "OCR preview must be generated by this run"
    );
    type_text(h, "误触");
    key(h, VK_DELETE);
    click(h, 96, 384);
    // Push the OCR result beyond the viewport. Click the first and last
    // visible rows after scrolling, then remove only the synthetic blank lines.
    for _ in 0..12 {
        key(h, VK_RETURN);
    }
    pause(200);
    wheel(h, 350, 400, 20);
    click(h, 96, 384);
    type_text(h, "新");
    #[cfg(feature = "visual-tests")]
    {
        key(h, VK_F10);
        pause(160);
    }
    // Drag the thumb down and confirm that the last line is addressable.
    drag(h, &[(911, 405), (911, 470), (911, 555)]);
    click(h, 96, 557);
    key(h, VK_END);
    type_text(h, "!");
    wheel(h, 350, 400, 20);
    click(h, 96, 384);
    key(h, VK_END);
    for _ in 0..12 {
        key(h, VK_DELETE);
    }
    pause(200);
    // Dismiss the exit, reselect and close prompts. None may clear the edits.
    key(h, VK_ESCAPE);
    key(h, VK_ESCAPE);
    click(h, 775, 615);
    key(h, VK_ESCAPE);
    click(h, 902, 62);
    key(h, VK_ESCAPE);
    click(h, 844, 62); // retry must not overwrite manual edits either
    key(h, VK_ESCAPE);
    pause(180);
    assert_eq!(
        OBSERVED.load(Ordering::SeqCst) & 0x3c00,
        0x3c00,
        "all OCR exits must protect edits"
    );
    click(h, 871, 615);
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
    assert!(
        s.starts_with("新海岸")
            && !s.contains("误触")
            && s.contains("北京")
            && s.contains("\r\n")
            && s.ends_with("!\0")
    );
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
            configure_video(h);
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
                exercise_panel(panel);
            } else {
                click(panel, 274, 31); // copy on the narrower scroll panel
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
            10 => exercise_review(h),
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
    pause(750); // Wait for the first frame after extracting the embedded encoder.
    key(panel, VK_ESCAPE);
    assert_eq!(wait(SHOT), h);
    assert!(find("DeskTwill · 录制边界", false).is_null());
    key(h, VK_ESCAPE);
    pause(120);
    key(h, VK_ESCAPE);
    pause(150);
    assert_eq!(
        OBSERVED.load(Ordering::SeqCst),
        63 | 64 | 128 | 256 | 512 | 0x3c00
    );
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
    click(panel, 343, 24);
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

// A separate process, so the GPUI event loop runs only once per executable.
#[cfg(feature = "visual-tests")]
#[test]
#[ignore = "focused recording flow via build.ps1 -VideoPreview"]
fn recording_preview() {
    let settings = tempfile::tempdir().unwrap();
    let db = crate::store::Store::open(settings.path()).unwrap();
    options::Options {
        onboarded: true,
        plugins: [(String::from("capture"), true)].into(),
        closing: options::Closing::Exit,
        manual_only: true,
        ..Default::default()
    }
    .save(&db)
    .unwrap();
    drop(db);
    CALLS.store(9, Ordering::SeqCst);
    let driver = thread::spawn(|| {
        let main = wait("DeskTwill");
        let result = std::panic::catch_unwind(|| {
            trigger();
            let h = wait("DeskTwill · 截图");
            assert_eq!(unsafe { GetDpiForWindow(h) }, 96);
            key(h, VK_F3);
            pause(120);
            drag(h, &[(140, 140), (500, 340)]);
            configure_video(h);
            let panel = wait("DeskTwill · 采集中");
            pause(1200);
            exercise_panel(panel);
            assert_eq!(wait("DeskTwill · 截图"), h);
            exercise_review(h);
            pause(250);
            assert!(find("DeskTwill · 截图", true).is_null());
            assert_eq!(OBSERVED.load(Ordering::SeqCst) & (63 | 512), 63 | 512);
        });
        unsafe {
            PostMessageW(main, WM_CLOSE, 0, 0);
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
    crate::video::compare_demo();
}

#[test]
#[ignore = "opens real GPUI windows using synthetic pixels, requires interactive Windows"]
fn gpui_synthetic_desktop() {
    if desktop::pictures::active() {
        assert_eq!(desktop::test_desktop(), Some(true));
        launch(
            Services {
                capture: synthetic,
                recover,
                publish: sink,
                on_window: |_, _, _| Box::new(()),
            },
            None,
        );
        return;
    }
    let settings = tempfile::tempdir().unwrap();
    let path = settings.path().join("theme.txt");
    let driver = thread::spawn(move || {
        let result = std::panic::catch_unwind(|| exercise(&path));
        for title in [
            "打开图片",
            "保存图片副本",
            desktop::pictures::TITLE,
            "保存录屏",
            "DeskTwill · 采集中",
            "DeskTwill · 截图倒计时",
            "另存截图",
            "DeskTwill · 截图",
            "DeskTwill",
        ] {
            let h = find(title, false);
            if !h.is_null() {
                unsafe {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                    if matches!(title, "打开图片" | "保存图片副本") {
                        pause(300);
                    }
                    if title == "DeskTwill" {
                        pause(250);
                        if result.is_ok() {
                            let dpi = GetDpiForWindow(h) as i32;
                            click(h, 278 * dpi / 96, 327 * dpi / 96);
                            pause(180);
                        }
                        key(h, VK_X);
                        if result.is_err() {
                            pause(200);
                            // If the failed flow left an edit open, accept only
                            // this isolated test process's discard confirmation.
                            let dpi = GetDpiForWindow(h) as i32;
                            click(h, 570 * dpi / 96, 330 * dpi / 96);
                        }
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
        let left_loupe = image::open(".local/previews/loupe.png")
            .unwrap()
            .into_rgb8();
        // At (145,145) the fixture has a 6 px teal stripe, magnified to 24 px.
        // Inspect a row away from the reticle and check both sharp transitions.
        for x in (1..88).chain(92..150) {
            let expected = if (80..104).contains(&x) {
                [0x0a, 0x76, 0x6a]
            } else {
                [0xff, 0xfc, 0xf2]
            };
            assert_eq!(left_loupe.get_pixel(167 + x, 205).0, expected, "column {x}");
        }
        let png = image::open(".local/previews/annotated.png")
            .unwrap()
            .into_rgb8();
        assert!(png.pixels().any(|p| p.0 == [0x2e, 0x76, 0xeb]));
        let mut mismatches = 0;
        for y in 3..457 {
            for x in 3..797 {
                // Check every exported pixel against the frame in which it is unobstructed.
                let frame = if x < 400 { &preview } else { &left_loupe };
                mismatches += usize::from(frame.get_pixel(x + 100, y + 92) != png.get_pixel(x, y));
            }
        }
        println!("GPUI vs annotated PNG interior RGB mismatches: {mismatches}");
        assert_eq!(mismatches, 0);
    }
}
