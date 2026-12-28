mod caret;
mod desktop;
mod icons;
mod launcher;
mod options;
mod overlay;
mod text_field;
mod theme;
mod updates;

use crate::{
    capture,
    frame::{Bitmap, Scene, Snapshot},
    geometry::Rect,
    native, output,
};
use anyhow::Result;
use gpui::{App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use std::borrow::Cow;
use windows_sys::Win32::Foundation::HWND;

fn ui_font() -> gpui::Font {
    let mut font = gpui::font(crate::fonts::primary());
    font.fallbacks = Some(gpui::FontFallbacks(std::sync::Arc::new(
        crate::fonts::FAMILIES
            .into_iter()
            .filter(|s| *s != crate::fonts::primary())
            .map(str::to_owned)
            .collect(),
    )));
    font
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Copy,
    Save,
    Cancel,
}

#[derive(Clone, Copy)]
struct Services {
    capture: fn() -> Result<Snapshot>,
    recover: fn(&Scene, Rect) -> Result<Bitmap>,
    publish: fn(HWND, Action, Cow<'_, Bitmap>) -> Result<Option<&'static str>>,
    #[cfg(test)]
    on_window: fn(&mut gpui::Window, &App, &'static str) -> Box<dyn std::any::Any>,
}

#[cfg(test)]
impl Services {
    fn observe<T: 'static>(
        self,
        window: &mut gpui::Window,
        cx: &gpui::Context<T>,
        role: &'static str,
    ) {
        let handle = (self.on_window)(window, cx, role);
        cx.on_release(move |_, _| drop(handle)).detach();
    }
}

struct Retry {
    area: Rect,
    monitors: Vec<Rect>,
    editor: crate::annotation::Editor,
}

enum Finish {
    Message(&'static str),
    Retry(Box<Retry>),
}

fn publish(owner: HWND, action: Action, image: Cow<'_, Bitmap>) -> Result<Option<&'static str>> {
    match action {
        Action::Copy => {
            output::copy(owner, &image)?;
            Ok(Some("图片已复制到剪贴板"))
        }
        Action::Save => {
            let Some(path) = output::save_path(owner)? else {
                return Ok(None);
            };
            output::save_png(&path, image.into_owned())?;
            Ok(Some("PNG 图片已保存"))
        }
        Action::Cancel => unreachable!(),
    }
}

// Only a locally staged dist build can opt into the synthetic inspection profile.
// Never redirect login startup or isolated launch checks.
fn inspection_dir() -> Option<&'static std::path::PathBuf> {
    static DIR: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        if desktop::isolated()
            || !std::env::args_os().any(|a| a == "--preview")
            || std::env::args_os().any(|a| a == "--startup")
        {
            return None;
        }
        staged_inspection_dir(&std::env::current_exe().ok()?)
    })
    .as_ref()
}

fn staged_inspection_dir(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let dist = exe.parent()?;
    if dist.file_name()? != "dist" {
        return None;
    }
    let local = dist.parent()?.join(".local");
    let path = local.join("inspect-10000/DeskTwill");
    path.join("desktwill.sqlite3").is_file().then_some(path)
}

#[test]
fn inspection_requires_a_staged_binary_and_separate_profile() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let local = root.path().join(".local");
    let dir = local.join("inspect-10000/DeskTwill");
    let exe = root.path().join("dist/DeskTwill.exe");
    std::fs::create_dir_all(&dir)?;
    assert!(staged_inspection_dir(&exe).is_none());
    let db = crate::store::Store::open(&dir)?;
    assert_eq!(staged_inspection_dir(&exe), Some(dir.clone()));
    assert!(staged_inspection_dir(&root.path().join("DeskTwill.exe")).is_none());
    drop(db);
    Ok(())
}

pub fn run() {
    let path = inspection_dir().cloned().or_else(|| {
        std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .map(|dir| crate::store::profile_dir(&dir))
    });
    launch(
        Services {
            capture: capture::freeze,
            recover: capture::recover,
            publish,
            #[cfg(test)]
            on_window: |_, _, _| Box::new(()),
        },
        path,
    );
}

fn startup() -> bool {
    !desktop::isolated() && std::env::args_os().any(|arg| arg == "--startup")
}

fn title(text: &'static str) -> Option<TitlebarOptions> {
    Some(TitlebarOptions {
        title: Some(text.into()),
        appears_transparent: true,
        ..Default::default()
    })
}

const MAIN_WIDTH: u32 = 880;
const MAIN_HEIGHT: u32 = 580;

fn launcher_bounds(work: Rect, dpi: u32) -> Bounds<gpui::Pixels> {
    let scale = dpi as f32 / 96.;
    let fit = |available: i32, wanted: u32| {
        (available as f32 / scale - 16.)
            .floor()
            .clamp(1., wanted as f32)
    };
    let width = fit(work.width(), MAIN_WIDTH);
    let height = fit(work.height(), MAIN_HEIGHT);
    Bounds::new(
        gpui::point(
            px(((work.x + work.right) as f32 / scale - width) * 0.5),
            px(((work.y + work.bottom) as f32 / scale - height) * 0.5),
        ),
        size(px(width), px(height)),
    )
}

#[test]
fn launcher_fits_the_primary_work_area_at_high_scale() {
    for (work, dpi) in [
        (Rect::new(48, 0, 1366, 720), 120),
        (Rect::new(0, 80, 1920, 1080), 192),
        (Rect::new(0, 0, 1280, 1024), 192),
    ] {
        let b = launcher_bounds(work, dpi);
        let scale = dpi as f32 / 96.;
        assert!(b.left() >= px(work.x as f32 / scale) && b.top() >= px(work.y as f32 / scale));
        assert!(
            b.right() <= px(work.right as f32 / scale)
                && b.bottom() <= px(work.bottom as f32 / scale)
        );
    }
    assert_eq!(
        launcher_bounds(Rect::new(0, 0, 1920, 1040), 96).size,
        size(px(880.), px(580.))
    );
}

fn launch(services: Services, data_dir: Option<std::path::PathBuf>) {
    native::init();
    if desktop::existing(startup()) {
        return;
    }
    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
        cx.bind_keys([overlay::loupe_binding()]);
        theme::Theme::init(cx, data_dir.as_ref().map(|dir| dir.join("theme.txt")));
        let foreground_check = desktop::foreground_check();
        let mut prefs = data_dir
            .as_deref()
            .and_then(|dir| crate::store::Store::open(dir).ok())
            .and_then(|db| options::Options::load(&db).ok())
            .unwrap_or_default();
        if foreground_check {
            // The script closes this non-interactive window with WM_CLOSE only.
            prefs.closing = options::Closing::Exit;
        }
        cx.set_global(prefs.capture);
        // Login is always silent. Any outstanding consent stays pending until
        // the first explicit activation, including a shortcut from the tray.
        let hidden = startup();
        let (key, events) = crate::hotkey::Hotkey::register(
            launcher::plugins::CAPTURE
                .enabled(&prefs)
                .then_some(prefs.keys[0].as_str()),
            desktop::isolated(),
        );
        #[cfg(test)]
        smoke::HOTKEY_THREAD.store(key.message_thread(), std::sync::atomic::Ordering::SeqCst);
        let main_bounds = native::primary_workspace()
            .map(|(r, dpi)| launcher_bounds(r, dpi))
            .unwrap_or_else(|| {
                Bounds::centered(
                    None,
                    size(px(MAIN_WIDTH as f32), px(MAIN_HEIGHT as f32)),
                    cx,
                )
            });
        let open = cx.open_window(
            WindowOptions {
                titlebar: title("DeskTwill"),
                window_bounds: Some(WindowBounds::Windowed(main_bounds)),
                show: !hidden && !foreground_check,
                focus: !hidden && !foreground_check,
                is_resizable: false,
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| launcher::Launcher::new(window, cx, services, key, data_dir, prefs))
            },
        );
        cx.spawn(async move |cx| {
            let main = match open.await {
                Ok(handle) => handle,
                Err(e) => {
                    if !foreground_check {
                        native::error(&format!("无法打开主窗口：{e}"));
                    }
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            let _ = main.update(cx, |view, w, cx| {
                if foreground_check
                    && native::show_test_window(
                        native::hwnd(w),
                        MAIN_WIDTH as i32,
                        MAIN_HEIGHT as i32,
                    )
                    .is_err()
                {
                    cx.quit();
                    return;
                }
                view.ready(hidden, w, cx)
            });
            while events.recv().await.is_ok() {
                if main.update(cx, |view, w, cx| view.start(w, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    });
}

#[cfg(test)]
pub(crate) mod sample;
#[cfg(test)]
mod smoke;
