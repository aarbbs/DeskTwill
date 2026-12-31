mod associations;
mod caret;
mod desktop;
mod icons;
mod launcher;
mod options;
mod overlay;
mod placement;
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

const DEFAULT_WIDTH: f32 = 1000.;
const DEFAULT_HEIGHT: f32 = 640.;
const MIN_WIDTH: f32 = 800.;
const MIN_HEIGHT: f32 = 480.;

// Reference viewport for the coordinate-based synthetic desktop scenarios.
#[cfg(test)]
const MAIN_WIDTH: u32 = 880;
#[cfg(test)]
const MAIN_HEIGHT: u32 = 580;

fn launcher_bounds(work: Rect, dpi: u32) -> Bounds<gpui::Pixels> {
    // Win32 reports device pixels. GPUI takes logical client bounds and adds
    // the native resize frame, so leave room for it even on a small display.
    let scale = dpi.max(96) as f32 / 96.;
    let available = size(work.width() as f32 / scale, work.height() as f32 / scale);
    let fit = |available: f32, wanted: f32| wanted.round().min((available - 32.).floor()).max(1.);
    let width = fit(
        available.width,
        (available.width * 0.60).clamp(DEFAULT_WIDTH, 1280.),
    );
    let height = fit(
        available.height,
        (available.height * 0.72).clamp(DEFAULT_HEIGHT, 864.),
    );
    Bounds::new(
        gpui::point(
            px(work.x as f32 / scale + (available.width - width) * 0.5),
            px(work.y as f32 / scale + (available.height - height) * 0.5),
        ),
        size(px(width), px(height)),
    )
}

fn launcher_min_size(bounds: Bounds<gpui::Pixels>) -> gpui::Size<gpui::Pixels> {
    size(
        bounds.size.width.min(px(MIN_WIDTH)),
        bounds.size.height.min(px(MIN_HEIGHT)),
    )
}

#[test]
fn launcher_fits_the_primary_work_area_at_high_scale() {
    for (work, dpi) in [
        (Rect::new(48, 0, 1366, 720), 120),
        (Rect::new(0, 80, 1920, 1080), 192),
        (Rect::new(0, 0, 1280, 1024), 192),
        (Rect::new(0, 0, 1280, 672), 144),
        (Rect::new(-1600, -300, 0, 600), 168),
        (Rect::new(0, 0, 3840, 2080), 240),
    ] {
        let b = launcher_bounds(work, dpi);
        let scale = dpi as f32 / 96.;
        let min = launcher_min_size(b);
        assert!(min.width <= b.size.width && min.height <= b.size.height);
        assert!(
            b.left() >= px(work.x as f32 / scale + 15.)
                && b.top() >= px(work.y as f32 / scale + 15.)
        );
        assert!(
            b.right() <= px(work.right as f32 / scale - 15.)
                && b.bottom() <= px(work.bottom as f32 / scale - 15.)
        );
        assert!((b.center().x - px((work.x + work.right) as f32 / (2. * scale))).abs() < px(0.01));
        assert!((b.center().y - px((work.y + work.bottom) as f32 / (2. * scale))).abs() < px(0.01));
    }
}

#[test]
fn launcher_scales_with_logical_workspace_and_caps_large_displays() {
    let desktop = launcher_bounds(Rect::new(0, 0, 1920, 1040), 96);
    assert_eq!(desktop.size, size(px(1152.), px(749.)));
    assert_eq!(desktop, launcher_bounds(Rect::new(0, 0, 3840, 2080), 192));
    assert_eq!(launcher_min_size(desktop), size(px(800.), px(480.)));
    assert_eq!(
        launcher_bounds(Rect::new(0, 0, 1366, 728), 96).size,
        size(px(1000.), px(640.))
    );
    assert_eq!(
        launcher_bounds(Rect::new(0, 0, 3840, 2080), 96).size,
        size(px(1280.), px(864.))
    );
    let small = launcher_bounds(Rect::new(0, 0, 1280, 720), 192);
    assert_eq!(small.size, size(px(608.), px(328.)));
    assert_eq!(launcher_min_size(small), small.size);
}

fn launch(services: Services, data_dir: Option<std::path::PathBuf>) {
    native::init();
    let picture = desktop::pictures::active();
    if picture && !desktop::pictures::valid_parent() {
        return;
    }
    let image = (!picture && !desktop::isolated())
        .then(|| associations::IMAGES.argument(std::env::args_os().skip(1)))
        .flatten();
    if !picture && desktop::existing(startup(), image.as_deref()) {
        return;
    }
    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
        cx.bind_keys([overlay::loupe_binding()]);
        theme::Theme::init(cx, data_dir.as_ref().map(|dir| dir.join("theme.txt")));
        let foreground_check = desktop::foreground_check();
        let (mut prefs, placement) = if picture {
            (
                options::Options {
                    onboarded: true,
                    closing: options::Closing::Exit,
                    viewer_defaults_seen: std::env::var_os("DESKTWILL_PICTURE_SEEN")
                        .is_some_and(|v| v == "1")
                        || cfg!(test) && std::env::var_os("DESKTWILL_VIEWER_SAMPLE").is_some(),
                    plugins: [("viewer".to_owned(), true)].into(),
                    ..Default::default()
                },
                None,
            )
        } else {
            data_dir
                .as_deref()
                .and_then(|dir| crate::store::Store::open(dir).ok())
                .map(|db| {
                    let prefs = options::Options::load(&db).unwrap_or_default();
                    (prefs, placement::Placement::load(&db))
                })
                .unwrap_or_default()
        };
        if foreground_check {
            // The script closes this non-interactive window with WM_CLOSE only.
            prefs.closing = options::Closing::Exit;
        }
        cx.set_global(prefs.capture);
        // Login is always silent. Any outstanding consent stays pending until
        // the first explicit activation, including a shortcut from the tray.
        let hidden = !picture
            && (startup()
                || (image.is_some()
                    && prefs.onboarded
                    && launcher::plugins::VIEWER.enabled(&prefs)));
        let (key, events) = crate::hotkey::Hotkey::register(
            launcher::plugins::CAPTURE
                .enabled(&prefs)
                .then_some(prefs.keys[0].as_str()),
            desktop::isolated(),
        );
        #[cfg(test)]
        smoke::HOTKEY_THREAD.store(key.message_thread(), std::sync::atomic::Ordering::SeqCst);
        let restored = placement
            .filter(|_| !foreground_check)
            .and_then(|p| p.restore(cx));
        let display_id = restored.as_ref().map(|(id, _)| *id);
        let main_bounds = restored.map(|(_, bounds)| bounds).unwrap_or_else(|| {
            WindowBounds::Windowed(
                native::primary_workspace()
                    .map(|(r, dpi)| launcher_bounds(r, dpi))
                    .unwrap_or_else(|| {
                        Bounds::centered(None, size(px(DEFAULT_WIDTH), px(DEFAULT_HEIGHT)), cx)
                    }),
            )
        });
        let open = cx.open_window(
            WindowOptions {
                titlebar: title(if picture {
                    desktop::pictures::TITLE
                } else {
                    "DeskTwill"
                }),
                display_id,
                window_bounds: Some(main_bounds),
                show: !hidden && !foreground_check,
                focus: !hidden && !foreground_check,
                is_resizable: true,
                window_min_size: (!foreground_check)
                    .then(|| launcher_min_size(main_bounds.get_bounds())),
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
                        DEFAULT_WIDTH as i32,
                        DEFAULT_HEIGHT as i32,
                    )
                    .is_err()
                {
                    cx.quit();
                    return;
                }
                if picture {
                    desktop::pictures::ready(native::hwnd(w));
                    return;
                }
                view.ready(hidden, w, cx);
                if let Some(path) = image {
                    view.queue_image(path, cx);
                }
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
