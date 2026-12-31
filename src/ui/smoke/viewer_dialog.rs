//! Exercise the native picker, including the Windows message loop during navigation.
use super::*;
use std::path::Path;

#[derive(Default)]
struct Picker<'a> {
    edit: HWND,
    folder: &'a str,
    at_folder: bool,
}

unsafe extern "system" fn visit_control(h: HWND, data: LPARAM) -> i32 {
    unsafe {
        let query = &mut *(data as *mut Picker);
        let mut class = [0u16; 32];
        let len = GetClassNameW(h, class.as_mut_ptr(), class.len() as i32);
        match String::from_utf16_lossy(&class[..len as usize]).as_str() {
            // cmb13 is the file name control. The search box is also an Edit.
            "Edit" if GetDlgCtrlID(h) == 0x47c => query.edit = h,
            "ToolbarWindow32" if !query.folder.is_empty() => {
                let mut title = [0u16; 1024];
                let n = GetWindowTextW(h, title.as_mut_ptr(), title.len() as i32);
                // The address bar prefix is localized.
                query.at_folder |=
                    String::from_utf16_lossy(&title[..n as usize]).ends_with(query.folder);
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
    let edit = controls(dialog, "").edit;
    assert!(!edit.is_null());
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(edit, &mut pid);
        assert_eq!(pid, std::process::id());
        assert_ne!(SetWindowTextW(edit, file.as_ptr()), 0);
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
    assert_eq!(VIEWER_WIDTH.load(Ordering::SeqCst), width);

    // Exercise the same owner message pump that previously re-entered GPUI.
    let dialog = open();
    assert!(desktop::send_image(h, &root.join("assets/mark.svg")));
    pause(200);
    assert_eq!(VIEWER_WIDTH.load(Ordering::SeqCst), width);
    cancel(dialog);
    wait_picture(128);
    println!(
        "Viewer navigated docs/screenshots, opened viewer.png, preserved it on cancel and deferred a shell request"
    );
}
