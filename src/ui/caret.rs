//! Shared insertion caret for GPUI text fields and screenshot annotations.
use crate::annotation::text::Buffer;
use gpui::{App, Bounds, Context, Pixels, Point, Task, Window, fill, point, px, rgb, size};
use std::time::Duration;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCaretBlinkTime, SPI_GETCARETWIDTH, SystemParametersInfoW,
};

pub(super) fn system_width() -> u32 {
    let mut width = 1u32;
    unsafe {
        SystemParametersInfoW(SPI_GETCARETWIDTH, 0, (&raw mut width).cast(), 0);
    }
    width.max(1)
}

// The Windows preference is in device pixels. Keep the IME anchor a full line.
pub(super) fn anchor(
    w: &Window,
    position: Point<Pixels>,
    viewport: Bounds<Pixels>,
    line_height: Pixels,
) -> Bounds<Pixels> {
    let width = px(system_width() as f32 / w.scale_factor());
    let left = w.pixel_snap(viewport.left());
    let right = w.pixel_snap(viewport.right()) - width;
    let x = w.pixel_snap(position.x).clamp(left, right.max(left));
    Bounds::new(
        point(x, w.pixel_snap(position.y)),
        size(width, w.pixel_snap(line_height)),
    )
}

pub(super) fn stem(w: &Window, line: Bounds<Pixels>, font_size: Pixels) -> Bounds<Pixels> {
    let text = w.text_system();
    let id = text.resolve_font(&super::ui_font());
    let height = w
        .pixel_snap(text.ascent(id, font_size) + text.descent(id, font_size).abs())
        .min(line.size.height);
    let y = w.pixel_snap(line.top() + (line.size.height - height) / 2.);
    Bounds::new(point(line.left(), y), size(line.size.width, height))
}

pub(super) fn paint(w: &mut Window, stem: Bounds<Pixels>, color: u32) {
    w.paint_quad(fill(stem, rgb(color)));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Caret {
    Hidden,
    Solid,
    Blink(u64),
}

impl Caret {
    pub fn for_buffer(buffer: &Buffer, revision: u64) -> Self {
        if buffer.marked.is_some() {
            Self::Solid
        } else if buffer.selection().is_empty() {
            Self::Blink(revision)
        } else {
            Self::Hidden
        }
    }

    // Called during paint. A different revision starts a fresh visible phase.
    // GPUI drops the state (and cancels its timer) when the caret leaves the view.
    pub fn visible(self, w: &mut Window, cx: &mut App) -> bool {
        self.phase(w.is_window_active(), w, cx, || unsafe {
            GetCaretBlinkTime()
        })
    }

    fn phase(
        self,
        active: bool,
        w: &mut Window,
        cx: &mut App,
        interval: impl FnOnce() -> u32,
    ) -> bool {
        if !active {
            return false;
        }
        match self {
            Self::Hidden => false,
            Self::Solid => true,
            Self::Blink(revision) => {
                w.use_keyed_state(("insertion-caret", revision), cx, |_, cx| {
                    Blink::new(interval(), cx)
                })
                .read(cx)
                .visible
            }
        }
    }
}

struct Blink {
    visible: bool,
    _timer: Option<Task<()>>,
}

impl Blink {
    fn interval(milliseconds: u32) -> Option<Duration> {
        match milliseconds {
            u32::MAX => None,                      // Windows' non-blinking setting.
            0 => Some(Duration::from_millis(530)), // Query failed.
            ms => Some(Duration::from_millis(u64::from(ms))),
        }
    }

    fn new(milliseconds: u32, cx: &mut Context<Self>) -> Self {
        let timer = Self::interval(milliseconds).map(|interval| {
            cx.spawn(async move |blink, cx| {
                loop {
                    cx.background_executor().timer(interval).await;
                    if blink
                        .update(cx, |state, cx| {
                            state.visible = !state.visible;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
        Self {
            visible: true,
            _timer: timer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_and_composition_have_distinct_carets() {
        let mut buffer = Buffer::default();
        assert_eq!(Caret::for_buffer(&buffer, 1), Caret::Blink(1));
        buffer.replace(None, "输入", false, None);
        buffer.select(0..buffer.value().len());
        assert_eq!(Caret::for_buffer(&buffer, 2), Caret::Hidden);
        buffer.replace(None, "zhong", true, None);
        assert_eq!(Caret::for_buffer(&buffer, 3), Caret::Solid);
        buffer.replace(None, "中", false, None);
        assert_eq!(Caret::for_buffer(&buffer, 4), Caret::Blink(4));
        assert_eq!(Blink::interval(u32::MAX), None);
        assert_eq!(Blink::interval(0), Some(Duration::from_millis(530)));
        assert_eq!(Blink::interval(400), Some(Duration::from_millis(400)));
    }

    #[cfg(feature = "visual-tests")]
    #[test]
    #[ignore = "requires GPUI test clock"]
    fn blink_changes_phase_on_the_system_interval_and_resets() {
        use gpui::{AppContext, TestAppContext, canvas, prelude::*};
        use std::{cell::Cell, rc::Rc};

        // Use a real GPUI paint pass on the in-memory test platform. No OS focus
        // is needed, and advancing the clock never changes the Windows blink rate.
        struct Probe {
            input: Rc<Cell<(Caret, bool, u32)>>,
            painted: Rc<Cell<Option<bool>>>,
        }
        impl Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let input = self.input.clone();
                let painted = self.painted.clone();
                canvas(
                    |_, _, _| (),
                    move |_, _, w, cx| {
                        let (caret, active, ms) = input.get();
                        painted.set(Some(caret.phase(active, w, cx, || ms)));
                    },
                )
                .size_full()
            }
        }
        let mut app = TestAppContext::single();
        let input = Rc::new(Cell::new((Caret::Blink(1), true, 500)));
        let painted = Rc::new(Cell::new(None));
        let window = app.add_window(|_, _| Probe {
            input: input.clone(),
            painted: painted.clone(),
        });
        let mut frame = |elapsed, caret, active, interval| {
            app.run_until_parked();
            app.background_executor
                .advance_clock(Duration::from_millis(elapsed));
            app.run_until_parked();
            input.set((caret, active, interval));
            painted.set(None);
            app.update_window(window.into(), |_, w, cx| w.draw(cx).clear(cx))
                .unwrap();
            painted.get().expect("caret did not paint")
        };
        assert!(frame(490, Caret::Blink(1), true, 500));
        assert!(!frame(20, Caret::Blink(1), true, 500));
        assert!(frame(0, Caret::Blink(2), true, 500));
        assert!(!frame(510, Caret::Blink(2), true, 500));
        assert!(frame(510, Caret::Blink(2), true, 500));
        assert!(!frame(0, Caret::Blink(2), false, 500));
        assert!(frame(700, Caret::Blink(2), true, 500));
        assert!(!frame(0, Caret::Hidden, true, 500));
        assert!(frame(700, Caret::Solid, true, 500));
        assert!(frame(0, Caret::Blink(3), true, u32::MAX));
        assert!(frame(700, Caret::Blink(3), true, u32::MAX));
    }
}
