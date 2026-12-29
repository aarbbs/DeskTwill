//! One reversible crop per newly created selection. Selection edits always win.
use super::*;
use capture::detect::{self, Request};

#[derive(Default)]
pub(super) struct Crop {
    pending: Option<Arc<Request>>,
    pub(super) original: Option<Rect>,
}

impl Crop {
    pub(super) fn cancel(&mut self) {
        if let Some(job) = self.pending.take() {
            job.cancel();
        }
    }

    pub(super) fn reset(&mut self) {
        self.cancel();
        self.original = None;
    }

    pub(super) fn running(&self) -> bool {
        self.pending.is_some()
    }

    fn finish(&mut self, job: &Arc<Request>) -> bool {
        if !self
            .pending
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, job))
        {
            return false;
        }
        self.pending = None;
        true
    }
}

impl Overlay {
    pub(super) fn crop_enabled(&self) -> bool {
        self.mode == Mode::Shot
            && self.product.is_none()
            && !self.busy
            && !self.closing
            && !self.crop.running()
            && !self.selection.dragging()
            && self.handle_offset.is_none()
            && self.editor.tool == Tool::Select
            && !self.editor.dragging()
            && !self.editor.composing()
            && self.editor.writing().is_none()
            && self
                .selection
                .chosen
                .is_some_and(|r| match self.crop.original {
                    Some(original) => original != r,
                    None => !self.editor.has_marks() && detect::eligible(&self.snap, r),
                })
    }

    pub(super) fn smart_crop(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if !self.crop_enabled() {
            return;
        }
        self.error = None;
        if let Some(original) = self.crop.original.take() {
            self.selection.chosen = Some(original);
            cx.notify();
            return;
        }
        let area = self.selection.chosen.unwrap();
        let snap = self.snap.clone();
        let job = Arc::new(Request::new());
        self.crop.pending = Some(job.clone());
        cx.spawn(async move |view, cx| {
            let worker = job.clone();
            let result = cx
                .background_executor()
                .spawn(async move { worker.detect(&snap, area) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if !this.crop.finish(&job) {
                    return;
                }
                cx.notify();
                if !this.crop_enabled() || this.selection.chosen != Some(area) {
                    return;
                }
                if job.expired() {
                    if !automatic {
                        this.error = Some("智能裁剪超时，已保留原选区".into());
                    }
                } else if let Some(rect) = result {
                    this.crop.original = Some(area);
                    this.selection.chosen = Some(rect);
                } else if !automatic {
                    this.error = Some("未找到清晰的图片边界，已保留原选区".into());
                }
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_completion_cannot_clear_new_request_or_original() {
        let first = Arc::new(Request::new());
        let second = Arc::new(Request::new());
        let mut crop = Crop {
            pending: Some(first.clone()),
            original: None,
        };
        crop.cancel();
        assert!(first.expired());
        crop.pending = Some(second.clone());
        assert!(!crop.finish(&first));
        assert!(crop.finish(&second));
        crop.original = Some(Rect::new(-10, 0, 80, 90));
        crop.cancel();
        assert!(crop.original.is_some());
        crop.reset();
        assert!(crop.original.is_none());
    }
}
