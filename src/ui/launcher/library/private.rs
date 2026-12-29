use super::*;
use crate::store::valid_account;
use std::time::Instant;

pub(super) struct Reveal {
    pub field: Field,
    until: Instant,
    _timer: Task<()>,
}

impl Library {
    pub(in crate::ui::launcher) fn temporary_count(&self) -> usize {
        self.db.as_ref().map_or(0, |db| db.session().count())
    }

    pub(in crate::ui::launcher) fn conceal(&mut self) {
        self.revealed = None;
        self.account = None;
        self.previous_account = None;
    }

    pub(in crate::ui::launcher) fn privacy_check(&mut self, hidden: bool) {
        if hidden
            || self
                .revealed
                .as_ref()
                .is_some_and(|r| Instant::now() >= r.until)
        {
            self.conceal();
        }
    }

    pub(in crate::ui::launcher) fn schedule_expiry(&mut self, cx: &mut Context<Launcher>) {
        let Some(db) = &self.db else { return };
        let session = db.session();
        let next = session.next_expiry();
        if let Some((id, _)) = &self.preview
            && *id < 0
            && db.guard(*id).is_err()
        {
            self.clear_preview(cx);
            self.notice = Some(("临时记录已失效", false));
        }
        self.expiry = next.map(|at| {
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(at.saturating_duration_since(Instant::now()))
                    .await;
                let _ = view.update(cx, |app, cx| {
                    let lib = &mut app.library;
                    lib.schedule_expiry(cx);
                    if lib.section == Section::History {
                        lib.reload(cx);
                    }
                    cx.notify();
                });
            })
        });
    }

    pub(super) fn show_private(
        &mut self,
        id: i64,
        w: &Window,
        cx: &mut Context<Launcher>,
    ) -> Result<()> {
        let Some((current, PreviewContent::Private(guard))) = &self.preview else {
            return Ok(());
        };
        ensure!(*current == id && w.is_window_active());
        let text = self.database()?.private_text(id, true)?;
        let now = Instant::now();
        let timeout = now + Duration::from_secs(10);
        let until = guard.expires.map_or(timeout, |expiry| expiry.min(timeout));
        ensure!(until > now);
        let timer = cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(until.saturating_duration_since(Instant::now()))
                .await;
            let _ = view.update(cx, |app, cx| {
                app.library.conceal();
                cx.notify();
            });
        });
        self.revealed = Some(Reveal {
            field: Field::preview(text),
            until,
            _timer: timer,
        });
        Ok(())
    }

    pub(super) fn copy_private(
        &mut self,
        id: i64,
        w: &Window,
        cx: &mut Context<Launcher>,
    ) -> Result<()> {
        let owner = native::hwnd(w);
        let text = self.database()?.private_text(id, false)?;
        let sequence = clipboard::copy_private(owner, text)?;
        let owner = owner as usize;
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(30))
                .await;
            crate::output::expire_private(owner, sequence);
        })
        .detach();
        if id < 0 {
            self.database()?.session().remove(id);
            self.clear_preview(cx);
            self.release_rows(cx);
            self.reload(cx);
        }
        self.notice = Some(("已复制，30 秒后尝试清除此副本", false));
        Ok(())
    }

    pub(super) fn account_target(&self) -> Option<i64> {
        let field = self.account.as_ref()?;
        let (id, _) = self.preview.as_ref()?;
        (field.buffer.marked.is_none()
            && valid_account(field.buffer.value())
            && self.previous_account.as_deref() != Some(field.buffer.value().trim()))
        .then_some(*id)
    }

    pub(super) fn save_account(&mut self, id: i64, cx: &mut Context<Launcher>) -> Result<()> {
        if self.account_target() != Some(id) {
            return Ok(());
        }
        let account = self.account.as_ref().unwrap().buffer.value();
        self.database()?.annotate(id, account)?;
        self.clear_preview(cx);
        self.search_cache = Default::default();
        self.release_rows(cx);
        self.reload(cx);
        self.load(id, None, cx)
    }
}
