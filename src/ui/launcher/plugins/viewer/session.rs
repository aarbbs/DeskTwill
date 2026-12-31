use super::*;
use crate::ui::desktop::pictures::{self, Event};
use std::process::Child;
use windows_sys::Win32::Foundation::HWND;

#[derive(Clone, Copy)]
enum AfterClose {
    Disable,
    Quit,
}

// Owned by the launcher, independent of the current page and its decoded image.
#[derive(Default)]
pub(in crate::ui::launcher) struct Session {
    child: Option<Child>,
    handle: usize,
    queued: Option<PathBuf>,
    after: Option<AfterClose>,
}

impl Session {
    pub(in crate::ui::launcher) fn running(&self) -> bool {
        self.child.is_some()
    }

    pub(super) fn window(&self) -> Option<HWND> {
        self.child
            .as_ref()
            .filter(|c| pictures::owns(self.handle, c.id()))
            .map(|_| self.handle as HWND)
    }

    fn forward(&mut self) -> bool {
        let Some(h) = self.window() else {
            return false;
        };
        if self.after.is_some() {
            pictures::restore(h);
            pictures::close(h);
            return true;
        }
        if let Some(path) = self.queued.take() {
            desktop::send_image(h, &path)
        } else {
            pictures::restore(h);
            true
        }
    }

    fn stop(&mut self, after: AfterClose) -> bool {
        if !self.running() {
            return false;
        }
        if self.after.is_none() {
            self.after = Some(after);
            if self.window().is_some() {
                self.forward();
            }
        }
        true
    }
}

impl Launcher {
    pub(in crate::ui::launcher) fn quit_with_pictures(&mut self, cx: &mut Context<Self>) {
        if !self.pictures.stop(AfterClose::Quit) {
            cx.quit();
        }
    }

    pub(in crate::ui::launcher) fn close_before_disabling(&mut self) -> bool {
        self.pictures.stop(AfterClose::Disable)
    }

    pub(in crate::ui::launcher) fn picture_event(
        &mut self,
        event: Event,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sender = match event {
            Event::GuideDismissed => {
                self.prefs.viewer_defaults_seen = true;
                cx.notify();
                return;
            }
            Event::Ready(h) | Event::Tools(h) | Event::Stay(h) | Event::Seen(h) => h,
        };
        if !self
            .pictures
            .child
            .as_ref()
            .is_some_and(|c| pictures::owns(sender, c.id()))
        {
            return;
        }
        match event {
            Event::Ready(h) => {
                self.pictures.handle = h;
                if self.prefs.viewer_defaults_seen {
                    pictures::dismiss(h as HWND);
                }
                if !self.pictures.forward() {
                    self.picture_error(cx);
                }
            }
            Event::Stay(_) => {
                // Cancelling a close initiated in the child should leave focus there.
                if self.pictures.after.take().is_none() {
                    return;
                }
                self.market.image_error(None);
                self.tray.restore(w);
                self.viewer.notice = Some("看图窗口仍在使用，已取消关闭。".into());
            }
            Event::Seen(_) => self.dismiss_defaults(cx),
            Event::Tools(_) => {
                self.tray.restore(w);
                self.open_entry(&VIEWER, Section::Home, w, cx);
            }
            Event::GuideDismissed => unreachable!(),
        }
        cx.notify();
    }

    fn picture_error(&mut self, cx: &mut Context<Self>) {
        self.viewer.notice = Some("无法连接看图窗口，请重试。".into());
        self.library.notice = Some(("无法连接看图窗口，请重试。", true));
        cx.notify();
    }

    pub(super) fn open_picture_window(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.picture_window || !VIEWER.enabled(&self.prefs) || self.pictures.after.is_some() {
            return;
        }
        if let Some(path) = path {
            self.pictures.queued = Some(path);
        }
        if self.pictures.running() {
            // A rapid reopen may arrive after HWND destruction but before process exit.
            if self.pictures.window().is_some() && !self.pictures.forward() {
                self.picture_error(cx);
            }
            return;
        }
        let child = match pictures::spawn(self.tray.handle(), self.prefs.viewer_defaults_seen) {
            Ok(child) => child,
            Err(_) => {
                self.pictures.queued = None;
                self.picture_error(cx);
                return;
            }
        };
        #[cfg(test)]
        crate::ui::smoke::PICTURE_PID.store(child.id(), std::sync::atomic::Ordering::SeqCst);
        self.pictures.child = Some(child);
        // TryWait only checks our own process handle. No permanent thread or global hook.
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if !view
                    .update(cx, |app, cx| {
                        let Some(child) = app.pictures.child.as_mut() else {
                            return false;
                        };
                        let result = match child.try_wait() {
                            Ok(None) => return true,
                            Ok(Some(status)) => status.success(),
                            Err(_) => false,
                        };
                        let session = std::mem::take(&mut app.pictures);
                        if !result || session.handle == 0 {
                            app.picture_error(cx);
                        } else {
                            match session.after {
                                Some(AfterClose::Disable) => {
                                    app.market.image_error(None);
                                    if app.library.section == Section::Viewer {
                                        app.library.section = Section::Market;
                                    }
                                    if app.set_plugin_enabled(&VIEWER, false, cx).is_err() {
                                        app.market.image_error(Some(
                                            "无法保存图片工具开关，请检查本地数据目录。",
                                        ));
                                    }
                                }
                                Some(AfterClose::Quit)
                                    if !app.busy && app.save_before_close(cx) =>
                                {
                                    cx.quit()
                                }
                                None if session.queued.is_some() => {
                                    app.open_picture_window(session.queued, cx);
                                }
                                _ => {}
                            }
                        }
                        cx.notify();
                        false
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
}
