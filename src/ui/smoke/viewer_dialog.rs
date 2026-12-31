//! Exercise the native picker, including the Windows message loop during navigation.
use super::*;
use std::path::Path;

#[derive(Default)]
struct Picker<'a> {
    edit: HWND,
    folder: &'a str,
    at_folder: bool,
}

// GetWindowTextW does not read another process's child controls.
fn control_text(h: HWND, buf: &mut [u16]) -> usize {
    let mut n = 0;
    unsafe {
        SendMessageTimeoutW(
            h,
            WM_GETTEXT,
            buf.len(),
            buf.as_mut_ptr() as isize,
            SMTO_ABORTIFHUNG,
            500,
            &mut n,
        );
    }
    n.min(buf.len())
}

unsafe extern "system" fn visit_control(h: HWND, data: LPARAM) -> i32 {
    unsafe {
        let query = &mut *(data as *mut Picker);
        let mut class = [0u16; 32];
        let len = GetClassNameW(h, class.as_mut_ptr(), class.len() as i32);
        match String::from_utf16_lossy(&class[..len as usize]).as_str() {
            // The open dialog uses cmb13. Save As may use edt1 or an
            // embedded edit with an unrelated ID. Never select the search box.
            "Edit" => {
                let mut text = [0u16; 1024];
                let n = control_text(h, &mut text);
                let value = String::from_utf16_lossy(&text[..n]);
                if matches!(GetDlgCtrlID(h), 0x47c | 0x480) || value.contains("01 远山 - 副本")
                {
                    query.edit = h;
                }
            }
            "ToolbarWindow32" if !query.folder.is_empty() => {
                let mut title = [0u16; 1024];
                let n = control_text(h, &mut title);
                // The address bar prefix is localized.
                query.at_folder |= String::from_utf16_lossy(&title[..n]).ends_with(query.folder);
            }
            _ => {}
        }
        1
    }
}

fn controls(dialog: HWND, folder: &str) -> Picker<'_> {
    let mut query = Picker {
        folder,
        ..Default::default()
    };
    unsafe {
        EnumChildWindows(dialog, Some(visit_control), (&raw mut query) as isize);
    }
    query
}

fn navigate(dialog: HWND, dir: &Path) {
    let path = dir.to_str().unwrap();
    submit(dialog, path);
    for _ in 0..80 {
        if controls(dialog, path).at_folder {
            return;
        }
        pause(40);
    }
    panic!("Did not navigate to {dir:?}");
}

fn submit(dialog: HWND, name: &str) {
    let file: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let edit = (0..50)
        .find_map(|_| {
            let edit = controls(dialog, "").edit;
            if edit.is_null() {
                pause(40);
                None
            } else {
                Some(edit)
            }
        })
        .expect("file name input");
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(edit, &mut pid);
        assert!(pid == std::process::id() || pid == PICTURE_PID.load(Ordering::SeqCst));
        let mut accepted = 0;
        assert_ne!(
            SendMessageTimeoutW(
                edit,
                WM_SETTEXT,
                0,
                file.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                1000,
                &mut accepted
            ),
            0
        );
        assert_ne!(accepted, 0);
        assert_ne!(PostMessageW(dialog, WM_COMMAND, IDOK as usize, 0), 0);
    }
    pause(150);
}

pub(super) fn exercise(h: HWND, dpi: i32) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let docs = root.join("docs");
    let png = docs.join("screenshots/viewer.png");
    let width = image::image_dimensions(png).unwrap().0;
    let open = || {
        click(h, 810 * dpi / 96, 94 * dpi / 96);
        let dialog = wait("打开图片");
        assert_eq!(unsafe { GetWindow(dialog, GW_OWNER) }, h);
        assert_eq!(unsafe { IsWindowEnabled(h) }, 0);
        assert_ne!(
            unsafe { GetWindowThreadProcessId(h, std::ptr::null_mut()) },
            unsafe { GetWindowThreadProcessId(dialog, std::ptr::null_mut()) }
        );
        dialog
    };
    let dialog = open();
    // Windows may restore the last folder even with lpstrInitialDir.
    navigate(dialog, &docs);
    navigate(dialog, &docs.join("screenshots"));
    submit(dialog, "viewer.png");
    wait_picture(width);
    let cancel = |dialog| {
        unsafe {
            assert_ne!(PostMessageW(dialog, WM_CLOSE, 0, 0), 0);
        }
        pause(300);
        assert!(find("打开图片", true).is_null());
        assert_ne!(unsafe { IsWindowEnabled(h) }, 0);
    };
    cancel(open());
    assert_eq!(current_width(), width);

    // Exercise the same owner message pump that previously re-entered GPUI.
    let dialog = open();
    assert!(desktop::send_image(h, &root.join("assets/mark.svg")));
    pause(200);
    assert_eq!(current_width(), width);
    cancel(dialog);
    wait_picture(128);
    println!(
        "Viewer navigated docs/screenshots, opened viewer.png, preserved it on cancel and deferred a shell request"
    );
}

pub(super) fn save(h: HWND, dpi: i32, dest: &Path) {
    let open = || {
        click(h, 810 * dpi / 96, 94 * dpi / 96);
        let dialog = wait("保存图片副本");
        assert_eq!(unsafe { GetWindow(dialog, GW_OWNER) }, h);
        dialog
    };
    let dialog = open();
    unsafe {
        assert_ne!(PostMessageW(dialog, WM_CLOSE, 0, 0), 0);
    }
    pause(300);
    assert!(!dest.exists());
    submit(open(), dest.to_str().unwrap());
    for _ in 0..100 {
        if dest.is_file() {
            return;
        }
        pause(50);
    }
    panic!("No image copy after save");
}

// Exercise the launcher's independent conversion job while the child has an unsaved crop.
pub(super) fn convert(h: HWND, dpi: i32, source: &Path, dest: &Path) {
    let press = |x, y| {
        click(h, x * dpi / 96, y * dpi / 96);
        pause(180);
    };
    press(786, 289);
    let dialog = wait("打开图片");
    assert_eq!(unsafe { GetWindow(dialog, GW_OWNER) }, h);
    submit(dialog, source.to_str().unwrap());
    pause(240);
    press(335, 337);
    press(787, 337);
    let dialog = wait("保存图片副本");
    assert_eq!(unsafe { GetWindow(dialog, GW_OWNER) }, h);
    submit(dialog, dest.to_str().unwrap());
    for _ in 0..100 {
        if dest.is_file() {
            break;
        }
        pause(60);
    }
    let data = std::fs::read(dest).unwrap();
    assert_eq!(
        image::guess_format(&data).unwrap(),
        image::ImageFormat::WebP
    );
    assert_eq!(image::image_dimensions(dest).unwrap(), (1200, 600));
    println!("Converted SVG to WebP while preserving the independent editor");
}
