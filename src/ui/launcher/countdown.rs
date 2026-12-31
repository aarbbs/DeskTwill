//! No desktop pixels are requested until the timer has finished and disappeared.
use super::*;
use anyhow::Result;
use gpui::AsyncApp;
use std::time::Instant;
use windows_sys::Win32::Foundation::HWND;

struct Countdown {
    focus: FocusHandle,
    seconds: u8,
    escape: bool,
    done: async_channel::Sender<bool>,
}

pub(super) async fn wait(
    owner: HWND,
    seconds: u8,
    _services: Services,
    cx: &mut AsyncApp,
) -> Result<bool> {
    let (done, result) = async_channel::bounded(1);
    let popup = cx
        .update(|cx| {
            cx.open_window(
                WindowOptions {
                    titlebar: title("DeskTwill · 截图倒计时"),
                    kind: WindowKind::PopUp,
                    show: false,
                    focus: false,
                    is_movable: false,
                    is_resizable: false,
                    is_minimizable: false,
                    ..Default::default()
                },
                move |w, cx| {
                    cx.new(|cx| {
                        #[cfg(test)]
                        _services.observe(w, cx, "countdown");
                        let focus = cx.focus_handle();
                        w.focus(&focus, cx);
                        let cancel = done.clone();
                        w.on_window_should_close(cx, move |_, _| {
                            let _ = cancel.try_send(false);
                            false
                        });
                        Countdown {
                            focus,
                            seconds,
                            escape: false,
                            done,
                        }
                    })
                },
            )
        })
        .await?;
    // SetWindowPos synchronously sends WM_SIZE. Let GPUI process it outside
    // the view update, otherwise the cancel button keeps its initial bounds.
    let handle = popup.update(cx, |_, w, _| native::hwnd(w))?;
    let result = async {
        let escape = native::show_countdown(handle, owner)?;
        popup.update(cx, |view, _, cx| {
            view.escape = escape;
            view.start(cx);
            cx.notify();
        })?;
        Ok(result.recv().await.unwrap_or(false))
    }
    .await;
    native::remove_escape(handle);
    let hidden = native::Hidden::hide(handle);
    popup.update(cx, |_, w, _| w.remove_window())?;
    hidden?.keep_hidden();
    result
}

impl Countdown {
    fn start(&self, cx: &mut Context<Self>) {
        let seconds = self.seconds;
        let start = Instant::now();
        cx.spawn(async move |popup, cx| {
            for elapsed in 1..=seconds {
                let tick = Duration::from_secs(elapsed.into());
                cx.background_executor()
                    .timer(tick.saturating_sub(start.elapsed()))
                    .await;
                if popup
                    .update(cx, |view, cx| {
                        view.seconds = seconds - elapsed;
                        if view.seconds == 0 {
                            let _ = view.done.try_send(true);
                        } else {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn cancel(&self) {
        let _ = self.done.try_send(false);
    }
}

impl Render for Countdown {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .size_full()
            .flex()
            .items_center()
            .px(px(12.))
            .gap(px(8.))
            .font(ui_font())
            .text_size(px(14.))
            .text_color(rgb(p.text))
            .bg(rgb(p.panel))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _w, _| {
                #[cfg(all(test, feature = "visual-tests"))]
                if e.keystroke.key == "f10" {
                    _w.render_to_image()
                        .unwrap()
                        .save(".local/previews/countdown.png")
                        .unwrap();
                }
                if e.keystroke.key == "escape" {
                    this.cancel();
                }
            }))
            .child(icon(Icon::Timer, 20., p.accent))
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{} 秒后截图", self.seconds)),
            )
            .child(
                div()
                    .id("cancel-countdown")
                    .aria_label("取消截图")
                    .action_button(p.secondary, 1, cx.listener(|this, _, _, _| this.cancel()))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(COMPACT))
                    .px(px(10.))
                    .rounded(px(CONTROL_RADIUS))
                    .child("取消")
                    .when(self.escape, |b| {
                        b.aria_keyshortcuts("Escape").child(keycap("Esc", p))
                    }),
            )
    }
}
