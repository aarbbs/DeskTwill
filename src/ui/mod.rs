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

pub fn run() {
    let path = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .map(|dir| crate::store::profile_dir(&dir));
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

fn launch(services: Services, data_dir: Option<std::path::PathBuf>) {
    native::init();
    if desktop::existing(startup()) {
        return;
    }
    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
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
        let (key, events) = crate::hotkey::Hotkey::register(&prefs.keys[0], desktop::isolated());
        #[cfg(test)]
        smoke::HOTKEY_THREAD.store(key.message_thread(), std::sync::atomic::Ordering::SeqCst);
        let open = cx.open_window(
            WindowOptions {
                titlebar: title("DeskTwill"),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(MAIN_WIDTH as f32), px(MAIN_HEIGHT as f32)),
                    cx,
                ))),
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
