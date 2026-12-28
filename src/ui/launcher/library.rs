use super::{editor::Draft, *};
use crate::{
    clipboard,
    store::{Clip, Entry, PAGE_SIZE, Store},
};
use anyhow::{Context as _, Result, ensure};
use gpui::Stateful;
use std::path::PathBuf;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Enter(&'static plugins::Plugin),
    Open(Filter),
    Tools,
    Search,
    ClearQuery,
    FinishSearch,
    Back,
    Prev,
    Next,
    Toggle,
    Delete(i64),
    Clear,
    Confirm,
    Cancel,
    New,
    Edit(i64),
    Preview(i64),
    FromClip(i64),
    Copy(i64),
    CopyDraft,
    DiscardDraft,
    Pin(i64),
}

#[derive(Clone, Copy)]
enum Confirm {
    Enable,
    Clear,
    Delete(i64),
}

struct Row {
    item: Entry,
    image: Option<Arc<RenderImage>>,
}

enum PreviewContent {
    Text(String),
    Image(Arc<RenderImage>),
}

#[derive(Clone, Copy, Default)]
struct Bookmark {
    filter: Filter,
    page: usize,
    selected: Option<i64>,
}
#[derive(Default)]
pub(super) struct Library {
    bookmarks: [Option<Bookmark>; 2],
    db: Option<Store>,
    dir: Option<PathBuf>,
    #[cfg(not(test))]
    listener: Option<clipboard::Listener>,
    pub(super) recording: bool,
    pub(super) searching: bool,
    pub(super) queries: [Draft; 2],
    pub(super) open: bool,
    pub(super) filter: Filter,
    rows: Vec<Row>,
    total: usize,
    page: usize,
    confirm: Option<Confirm>,
    pub(super) draft: Option<Draft>,
    save_failed: bool,
    pub(super) discard: bool,
    preview: Option<(i64, PreviewContent)>,
    loading: Option<Task<()>>,
    search_task: Option<Task<()>>,
    pub(super) notice: Option<(&'static str, bool)>,
}

impl Library {
    #[cfg(all(test, feature = "visual-tests"))]
    pub(super) fn previewing(&self) -> bool {
        self.preview.is_some()
    }

    pub(super) fn new(dir: Option<PathBuf>, cx: &mut Context<Launcher>) -> Self {
        let mut library = Self {
            dir,
            ..Default::default()
        };
        if library.connect(cx).is_err() {
            library.notice = Some(("本地数据不可用", true));
        }
        library
    }

    fn connect(&mut self, cx: &mut Context<Launcher>) -> Result<()> {
        let dir = self.dir.as_ref().context("没有本地数据目录")?;
        let db = Store::open(dir)?;
        self.db = Some(db);
        plugins::load(self, cx)
    }

    pub(super) fn listen(&mut self, _cx: &mut Context<Launcher>) -> Result<()> {
        #[cfg(not(test))]
        {
            if desktop::isolated() {
                self.recording = true;
                return Ok(());
            }
            let (tx, rx) = async_channel::bounded(1);
            self.listener = Some(clipboard::Listener::start(
                self.dir.clone().context("没有数据目录")?,
                tx,
            )?);
            _cx.spawn(async move |view, cx| {
                while let Ok(change) = rx.recv().await {
                    if view
                        .update(cx, |this, cx| {
                            let library = &mut this.library;
                            if !library.recording {
                                return;
                            }
                            if change.is_err() {
                                library.notice = Some(("历史记录写入失败", true));
                            } else if library.open
                                && library.filter != Filter::Notes
                                && library.confirm.is_none()
                            {
                                library.reload(cx);
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        self.recording = true;
        Ok(())
    }

    pub(super) fn database(&self) -> Result<&Store> {
        self.db.as_ref().context("本地数据不可用")
    }

    fn release_rows(&mut self, cx: &mut Context<Launcher>) {
        for row in self.rows.drain(..) {
            if let Some(image) = row.image {
                cx.drop_image(image, None);
            }
        }
    }

    pub(super) fn refresh(&mut self, cx: &mut Context<Launcher>) {
        if self.open {
            self.reload(cx)
        }
    }
    fn reload(&mut self, cx: &mut Context<Launcher>) {
        self.search_task = None;
        let result = self.database().and_then(|db| {
            if self.queries[self.index()].buffer.value().trim().is_empty() {
                db.page(self.filter, self.page)
            } else {
                db.search(
                    self.filter,
                    self.page,
                    self.queries[self.index()].buffer.value(),
                )
            }
        });
        self.apply_rows(result, cx)
    }
    fn apply_rows(&mut self, result: Result<(usize, Vec<Entry>)>, cx: &mut Context<Launcher>) {
        self.release_rows(cx);
        self.total = 0;
        match result {
            Ok((total, rows)) => {
                self.total = total;
                self.page = self.page.min(total.saturating_sub(1) / PAGE_SIZE);
                self.rows = rows
                    .into_iter()
                    .map(|mut item| {
                        let image = item
                            .thumbnail
                            .take()
                            .map(super::super::overlay::render_bitmap);
                        Row { item, image }
                    })
                    .collect();
            }
            Err(_) => self.notice = Some(("无法读取本地数据，请检查目录权限", true)),
        }
    }

    // Decode only the selected full-size entry. Dropping the task when navigating
    // away also prevents a late result from overwriting a newer copy.
    fn load(
        &mut self,
        id: i64,
        preview: bool,
        w: &mut Window,
        cx: &mut Context<Launcher>,
    ) -> Result<()> {
        let dir = self.dir.clone().context("没有数据目录")?;
        self.notice = Some((
            if preview {
                "正在加载预览…"
            } else {
                "正在复制…"
            },
            false,
        ));
        self.loading = Some(cx.spawn_in(w, async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut clip = Store::load_clip(&dir, id)?;
                    if preview
                        && let Clip::Image(image) = &mut clip
                        && (image.width > 900 || image.height > 520)
                    {
                        let original = image::RgbaImage::from_raw(
                            image.width,
                            image.height,
                            std::mem::take(&mut image.bytes),
                        )
                        .context("无效图片")?;
                        let small = image::DynamicImage::ImageRgba8(original)
                            .thumbnail(900, 520)
                            .into_rgba8();
                        (image.width, image.height) = small.dimensions();
                        image.bytes = small.into_raw();
                    }
                    Ok::<_, anyhow::Error>(clip)
                })
                .await;
            let _ = view.update_in(cx, |this, w, cx| {
                let data = &mut this.library;
                data.notice = match result {
                    Ok(clip) if preview => {
                        let content = match clip {
                            Clip::Image(image) => {
                                PreviewContent::Image(super::super::overlay::render_bitmap(image))
                            }
                            Clip::Text(mut text) => {
                                if text.len() > 16_384 {
                                    text.truncate(text.floor_char_boundary(16_384));
                                    text.push_str("\n…（仅预览部分内容，复制可取全文）");
                                }
                                PreviewContent::Text(text)
                            }
                        };
                        data.preview = Some((id, content));
                        None
                    }
                    Ok(clip) => Some(if clipboard::copy(native::hwnd(w), clip).is_ok() {
                        ("已复制到剪贴板", false)
                    } else {
                        ("复制失败，请重试", true)
                    }),
                    Err(_) => Some(("无法读取此记录，请刷新列表", true)),
                };
                cx.notify();
            });
        }));
        Ok(())
    }

    pub(super) fn confirming(&self) -> bool {
        self.confirm.is_some()
    }
    pub(super) fn limit(&self) -> i64 {
        self.database()
            .and_then(Store::limit)
            .unwrap_or(crate::store::HISTORY_LIMIT)
    }
    pub(super) fn set_limit(&mut self, limit: i64, cx: &mut Context<Launcher>) -> Result<()> {
        self.db
            .as_mut()
            .context("本地数据不可用")?
            .set_limit(limit)?;
        if self.open && self.filter != Filter::Notes {
            self.clear_preview(cx);
            self.reload(cx)
        }
        Ok(())
    }
    pub(super) fn clear_history(&mut self, cx: &mut Context<Launcher>) -> Result<()> {
        self.db.as_mut().context("本地数据不可用")?.clear()?;
        self.clear_preview(cx);
        if self.open {
            self.reload(cx)
        }
        Ok(())
    }
    pub(super) fn set_recording(&mut self, enable: bool, cx: &mut Context<Launcher>) -> Result<()> {
        if self.recording == enable && self.database()?.recording()?.is_some() == enable {
            return Ok(());
        }
        self.database()?.set_recording(enable)?;
        if enable {
            if let Err(e) = self.listen(cx) {
                self.database()?.set_recording(false)?;
                return Err(e);
            }
        } else {
            #[cfg(not(test))]
            {
                self.listener = None;
            }
            self.recording = false;
        }
        Ok(())
    }
    fn index(&self) -> usize {
        usize::from(self.filter == Filter::Notes)
    }
    pub(super) fn query_mut(&mut self) -> &mut Draft {
        let n = self.index();
        &mut self.queries[n]
    }
    pub(super) fn input(&self) -> Option<&Draft> {
        if self.searching {
            Some(&self.queries[self.index()])
        } else {
            self.draft.as_ref()
        }
    }
    pub(super) fn input_mut(&mut self) -> Option<&mut Draft> {
        if self.searching {
            Some(self.query_mut())
        } else {
            self.draft.as_mut()
        }
    }
    pub(super) fn composing(&self) -> bool {
        self.input().is_some_and(|d| d.buffer.marked.is_some())
    }
    pub(super) fn query_changed(&mut self, cx: &mut Context<Launcher>) {
        self.search_task = None;
        self.query_mut().reveal = true;
        if self.composing() {
            return;
        }
        self.page = 0;
        self.notice = None;
        self.clear_preview(cx);
        self.draft = None;
        let query = self.queries[self.index()].buffer.value().trim().to_owned();
        let Some(dir) = self.dir.clone().filter(|_| !query.is_empty()) else {
            self.reload(cx);
            return;
        };
        self.release_rows(cx);
        self.total = 0;

        let filter = self.filter;
        // Full text is encrypted. Debounce on the UI thread and run DPAPI
        // and SQLite on a read-only worker. A new query drops the old task.
        self.search_task = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(125))
                .await;
            let result = cx
                .background_executor()
                .spawn(async move { Store::reader(&dir)?.search(filter, 0, &query) })
                .await;
            let _ = view.update(cx, |this, cx| {
                let library = &mut this.library;
                library.search_task = None;
                library.apply_rows(result, cx);
                cx.notify();
            });
        }));
    }
    fn clear_preview(&mut self, cx: &mut Context<Launcher>) {
        self.loading = None;
        if let Some((_, PreviewContent::Image(img))) = self.preview.take() {
            cx.drop_image(img, None)
        }
    }
    fn execute(&mut self, cmd: Command, w: &mut Window, cx: &mut Context<Launcher>) -> Result<()> {
        use Command::*;
        if self.confirm.is_some() && !matches!(cmd, Cancel | Back | Confirm) {
            return Ok(());
        }
        if !matches!(cmd, DiscardDraft | CopyDraft) {
            self.discard = false;
            ensure!(!self.composing(), "请先完成输入法选词");
            self.flush()?;
        }
        self.searching = false;
        self.notice = None;
        if self.open && matches!(cmd, Enter(_) | Tools | Back | New | FromClip(_)) {
            self.bookmarks[self.index()] = Some(Bookmark {
                filter: self.filter,
                page: self.page,
                selected: self
                    .draft
                    .as_ref()
                    .and_then(|d| d.id)
                    .or_else(|| self.preview.as_ref().map(|(id, _)| *id)),
            });
        }
        if matches!(cmd, Enter(_) | Open(_) | New) {
            self.open = true;
            if self.db.is_none() {
                self.connect(cx)?
            }
        }
        let notes = self.filter == Filter::Notes;
        let mut auto_select = false;
        let mut preferred = None;
        match cmd {
            Tools | Back if self.confirm.is_some() => self.confirm = None,
            Back if self.draft.is_some() || self.preview.is_some() => {
                self.draft = None;
                self.clear_preview(cx)
            }
            Tools | Back => {
                self.clear_preview(cx);
                self.draft = None;
                self.open = false;
                self.search_task = None;
                self.release_rows(cx);
                return Ok(());
            }
            Search => {
                self.searching = true;
                let d = self.query_mut();
                d.buffer.select(0..d.buffer.value().len());
                return Ok(());
            }
            ClearQuery => {
                *self.query_mut() = Draft::default();
                self.query_changed(cx);
                return Ok(());
            }
            FinishSearch => {
                auto_select = true;
            }
            Enter(plugin) => {
                self.clear_preview(cx);
                self.draft = None;
                let slot = usize::from(plugin.view == Filter::Notes);
                let cursor = self.bookmarks[slot].unwrap_or(Bookmark {
                    filter: plugin.view,
                    ..Default::default()
                });
                self.filter = cursor.filter;
                self.page = cursor.page;
                preferred = cursor.selected;
                auto_select = true;
            }
            Open(filter) => {
                self.clear_preview(cx);
                self.draft = None;
                self.filter = filter;
                self.page = 0;
                auto_select = true;
            }
            Prev | Next => {
                if matches!(cmd, Prev) && self.page == 0
                    || matches!(cmd, Next) && (self.page + 1) * PAGE_SIZE >= self.total
                {
                    return Ok(());
                }
                self.draft = None;
                self.clear_preview(cx);
                self.page = if matches!(cmd, Next) {
                    self.page + 1
                } else {
                    self.page.saturating_sub(1)
                };
            }
            DiscardDraft if !self.discard => {
                self.discard = true;
                self.notice = Some(("再次点击将放弃未保存的修改", true));
                return Ok(());
            }
            DiscardDraft => {
                self.discard = false;
                self.draft = None;
                self.save_failed = false
            }
            Toggle if self.recording => {
                self.set_recording(false, cx)?;
                self.notice = Some(("已暂停，原有记录仍保留", false))
            }
            Toggle => self.confirm = Some(self::Confirm::Enable),
            Clear => self.confirm = Some(self::Confirm::Clear),
            Delete(id) => self.confirm = Some(self::Confirm::Delete(id)),
            Cancel => self.confirm = None,
            Confirm => match self.confirm.take() {
                Some(self::Confirm::Enable) => {
                    self.set_recording(true, cx)?;
                    self.notice = Some(("已开启，仅记录之后复制的内容", false))
                }
                Some(self::Confirm::Clear) => {
                    self.clear_history(cx)?;
                    self.notice = Some(("已清空剪贴板历史", false))
                }
                Some(self::Confirm::Delete(id)) => {
                    self.database()?.delete(notes, id)?;
                    self.draft = None;
                    self.clear_preview(cx);
                    self.notice = Some(("已删除", false))
                }
                None => return Ok(()),
            },
            Pin(id) => self.database()?.toggle_pin(id)?,
            New | Edit(_) | FromClip(_) => {
                let (id, text) = match cmd {
                    Edit(id) => (Some(id), self.database()?.note(id)?),
                    FromClip(id) => {
                        let Clip::Text(text) = self.database()?.clip(id)? else {
                            return Ok(());
                        };
                        let text = text.replace('\t', "    ");
                        if text.len() > crate::annotation::text::MAX_BYTES {
                            self.notice = Some(("文字超过 16 KiB，请复制后分段粘贴", true));
                            return Ok(());
                        }
                        let id = self.database()?.save_note(None, &text)?;
                        (Some(id), text)
                    }
                    _ => (None, String::new()),
                };
                self.clear_preview(cx);
                self.filter = Filter::Notes;
                if !matches!(cmd, Edit(_)) {
                    *self.query_mut() = Draft::default();
                    self.page = 0
                }
                self.draft = Some(Draft::new(id, &text));
            }
            Preview(id) => {
                self.clear_preview(cx);
                return self.load(id, true, w, cx);
            }
            Copy(id) => return self.load(id, false, w, cx),
            CopyDraft => {
                let text = self
                    .draft
                    .as_ref()
                    .context("便签不可用")?
                    .buffer
                    .value()
                    .to_owned();
                ensure!(!text.is_empty());
                clipboard::copy(native::hwnd(w), Clip::Text(text))?;
                self.notice = Some(("已复制到剪贴板", false));
                return Ok(());
            }
        }
        self.reload(cx);
        if auto_select
            && let Some(row) = self
                .rows
                .iter()
                .find(|row| preferred == Some(row.item.id))
                .or_else(|| self.rows.first())
        {
            let id = row.item.id;
            if self.filter == Filter::Notes {
                self.draft = Some(Draft::new(Some(id), &self.database()?.note(id)?))
            } else {
                self.load(id, true, w, cx)?
            }
        }
        Ok(())
    }

    pub(super) fn flush(&mut self) -> Result<()> {
        if let Some(draft) = self.draft.as_mut() {
            ensure!(draft.buffer.marked.is_none(), "请先完成输入法选词");
            let text = draft.buffer.value();
            if !text.trim().is_empty() && text != draft.saved {
                let saved = self
                    .db
                    .as_ref()
                    .context("无法保存")?
                    .save_note(draft.id, text);
                self.save_failed = saved.is_err();
                draft.id = Some(saved?);
                draft.saved = text.to_owned();
            }
            self.save_failed = false;
        }
        Ok(())
    }
}

impl Launcher {
    pub(super) fn save_before_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.library.flush().is_err() {
            self.library.notice = Some(("便签未保存，请完成输入或复制备份", true));
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn library_command(&mut self, cmd: Command, w: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            return;
        }
        if self.settings.visible {
            self.leave_settings(w, cx);
            if let Command::Enter(plugin) = cmd
                && self.library.open
                && (self.library.filter == Filter::Notes) == (plugin.view == Filter::Notes)
            {
                return;
            }
        }
        self.guide = false;
        w.focus(&self.focus, cx);
        let failed = self.library.execute(cmd, w, cx).is_err();
        if failed {
            self.library.notice = Some((
                match cmd {
                    Command::Copy(_) | Command::CopyDraft => "复制失败，请重试",
                    Command::Back => "便签未保存，请完成输入或复制备份",
                    _ => "操作失败，请检查本地数据目录",
                },
                true,
            ));
        }
        cx.notify();
    }

    pub(super) fn library_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        if self.library.confirming() {
            if key == "escape" {
                self.library_command(Command::Cancel, w, cx)
            } else if key == "tab" {
                w.focus_next(cx)
            }
            return;
        }
        if key == "tab" {
            if mods.shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
            return;
        }
        if key == "f" && mods.control {
            self.library_command(Command::Search, w, cx);
            return;
        }
        if self.library.input().is_some() && self.focus.is_focused(w) {
            self.editor_key(e, w, cx);
            return;
        }
        if e.is_held {
            return;
        }
        match key {
            "escape" => self.library_command(Command::Back, w, cx),
            "left" => self.library_command(Command::Prev, w, cx),
            "right" => self.library_command(Command::Next, w, cx),
            "f1" => self.start(w, cx),
            _ => {}
        }
    }
}
fn button(
    label: &'static str,
    glyph: Option<Icon>,
    style: super::super::theme::Button,
    cmd: Command,
    cx: &Context<Launcher>,
) -> Stateful<Div> {
    let p = palette(cx);
    let id = match cmd {
        Command::Edit(id)
        | Command::Preview(id)
        | Command::Copy(id)
        | Command::FromClip(id)
        | Command::Pin(id)
        | Command::Delete(id) => id,
        _ => 0,
    };
    div()
        .id((label, id as usize))
        .aria_label(label)
        .tab_index(11)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .h(px(30.))
        .px(px(if glyph.is_some() { 7. } else { 11. }))
        .rounded(px(8.))
        .text_size(px(13.))
        .button(style)
        .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
        .on_click(cx.listener(move |this, _, w, cx| this.library_command(cmd, w, cx)))
        .when_some(glyph, |s, g| {
            s.child(icon(g, 17., style.fg))
                .tooltip(move |_, cx| cx.new(|_| Tip(label)).into())
        })
        .when(glyph.is_none(), |s| s.child(label))
}

impl Launcher {
    pub(super) fn library_panel(
        &mut self,
        viewport: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let panel = div().flex().flex_1().min_w_0().pb(px(18.)).pr(px(18.));
        let notes = self.library.filter == Filter::Notes;
        if let Some(confirm) = self.library.confirm {
            let (title, text, action, style) = match confirm {
                Confirm::Enable => (
                    "开启剪贴板历史？",
                    format!(
                        "运行时在本机加密保存新复制的文字和图片，最多 {} 条。可能包含密码或验证码，随时可以暂停或清空。",
                        self.library.limit()
                    ),
                    "开启记录",
                    p.primary,
                ),
                Confirm::Clear => (
                    "清空全部剪贴板历史？",
                    "删除所有历史记录，保留便签和系统剪贴板内容。此操作无法撤销。".into(),
                    "确认清空",
                    p.danger,
                ),
                Confirm::Delete(_) => (
                    if notes {
                        "删除这条便签？"
                    } else {
                        "删除这条记录？"
                    },
                    "删除后无法恢复。".into(),
                    "确认删除",
                    p.danger,
                ),
            };
            return panel.items_center().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(420.))
                    .gap(px(18.))
                    .p(px(24.))
                    .bg(rgb(p.panel))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(18.))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .line_height(px(24.))
                            .child(text),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(10.))
                            .child(button("取消", None, p.secondary, Command::Cancel, cx))
                            .child(button(action, None, style, Command::Confirm, cx)),
                    ),
            );
        }
        let field = self.field(true, cx);
        let data = &self.library;
        let mut top = div().flex().items_center().h(px(34.)).gap(px(4.)).child(
            div()
                .flex_1()
                .font_weight(FontWeight::BOLD)
                .text_size(px(17.))
                .child(if notes { "便签" } else { "剪贴板历史" }),
        );
        top = if notes {
            top.child(
                button("新建便签", None, p.primary, Command::New, cx).child(icon(
                    Icon::Plus,
                    15.,
                    p.primary.fg,
                )),
            )
        } else {
            top.child(button(
                if data.recording {
                    "暂停记录"
                } else {
                    "开启记录"
                },
                None,
                if data.recording {
                    p.secondary
                } else {
                    p.primary
                },
                Command::Toggle,
                cx,
            ))
        };
        let search = div()
            .flex()
            .items_center()
            .gap(px(7.))
            .h(px(34.))
            .px(px(8.))
            .rounded(px(8.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(if data.searching { p.accent } else { p.line }))
            .child(icon(Icon::Search, 16., p.muted))
            .child(div().h(px(24.)).flex_1().min_w_0().child(field))
            .when(!data.queries[data.index()].buffer.value().is_empty(), |s| {
                s.child(button(
                    "清除搜索",
                    Some(Icon::Close),
                    p.quiet,
                    Command::ClearQuery,
                    cx,
                ))
            });
        let mut tabs = div()
            .flex()
            .items_center()
            .h(px(32.))
            .gap(px(3.))
            .text_size(px(12.))
            .text_color(rgb(p.muted));
        if notes {
            tabs = tabs.child("置顶优先 · 按编辑时间排列")
        } else {
            for (label, f) in [
                ("全部", Filter::All),
                ("文字", Filter::Text),
                ("图片", Filter::Images),
            ] {
                tabs = tabs.child(button(
                    label,
                    None,
                    if data.filter == f {
                        p.selected
                    } else {
                        p.quiet
                    },
                    Command::Open(f),
                    cx,
                ))
            }
        }
        tabs = tabs
            .child(div().flex_1())
            .child(format!("{} 条", data.total));
        let mut list = div()
            .id(("entries", data.page * 4 + data.filter as usize))
            .flex()
            .flex_col()
            .gap(px(3.))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        for row in &data.rows {
            let item = &row.item;
            let id = item.id;
            let active = if notes {
                data.draft.as_ref().and_then(|d| d.id) == Some(id)
            } else {
                data.preview.as_ref().is_some_and(|(i, _)| *i == id)
            };
            let mut stamp = div()
                .size(px(36.))
                .flex_none()
                .rounded(px(9.))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(if notes { p.warning_bg } else { p.stage }));
            stamp = if let Some(im) = &row.image {
                stamp.child(img(im.clone()).size(px(36.)).rounded(px(8.)))
            } else if notes {
                stamp.child(icon(Icon::Note, 19., p.warning))
            } else {
                stamp.child(icon(Icon::Text, 18., p.accent))
            };
            let cmd = if notes {
                Command::Edit(id)
            } else {
                Command::Preview(id)
            };
            let title = div()
                .flex()
                .flex_col()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(p.text))
                        .font_weight(FontWeight::MEDIUM)
                        .child(item.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(p.muted))
                        .child(item.time.clone()),
                );
            list = list.child(
                div()
                    .id(("entry", id as usize))
                    .aria_label(if notes {
                        "编辑便签"
                    } else {
                        "预览记录"
                    })
                    .aria_selected(active)
                    .tab_index(20)
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap(px(10.))
                    .rounded(px(10.))
                    .h(px(50.))
                    .px(px(10.))
                    .button(if active { p.selected } else { p.quiet })
                    .focus_visible(|s| s.border_1().border_color(rgb(p.accent)))
                    .on_click(cx.listener(move |this, _, w, cx| this.library_command(cmd, w, cx)))
                    .child(stamp)
                    .child(title)
                    .when(item.pinned, |s| s.child(icon(Icon::Pin, 16., p.warning))),
            );
        }
        let mut bottom = div()
            .flex()
            .items_center()
            .h(px(42.))
            .flex_none()
            .gap(px(5.))
            .border_t_1()
            .border_color(rgb(p.line))
            .text_color(rgb(p.muted))
            .text_size(px(12.));
        if data.total > PAGE_SIZE {
            let pages = data.total.div_ceil(PAGE_SIZE);
            bottom = bottom
                .when(data.page > 0, |s| {
                    s.child(button(
                        "上一页",
                        Some(Icon::Previous),
                        p.quiet,
                        Command::Prev,
                        cx,
                    ))
                })
                .child(format!("{} / {}", data.page + 1, pages))
                .when(data.page + 1 < pages, |s| {
                    s.child(button(
                        "下一页",
                        Some(Icon::Next),
                        p.quiet,
                        Command::Next,
                        cx,
                    ))
                });
        } else if notes {
            bottom = bottom
                .child(icon(Icon::Note, 15., p.muted))
                .child("输入后自动保存")
        } else {
            bottom = bottom
                .child(icon(
                    Icon::History,
                    15.,
                    if data.recording { p.success } else { p.muted },
                ))
                .child(if data.recording {
                    "正在记录"
                } else {
                    "已暂停"
                });
        }
        bottom = bottom.child(div().flex_1()).when_else(
            notes,
            |s| s.child(keycap(&self.prefs.keys[5], p)),
            |s| s.child(button("清空历史", None, p.dismiss, Command::Clear, cx)),
        );
        let sidebar = div()
            .flex()
            .flex_col()
            .w(px(282.))
            .flex_none()
            .px(px(14.))
            .gap(px(8.))
            .child(top)
            .child(search)
            .child(tabs)
            .child(list)
            .child(bottom);
        let pane = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(13.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line));
        let bar = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(14.))
            .h(px(54.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line));
        let title = |label: &'static str| {
            div()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(label)
        };
        let status = |normal: &'static str| {
            let (msg, failed) = data.notice.unwrap_or((normal, false));
            div()
                .h(px(44.))
                .flex_none()
                .px(px(16.))
                .flex()
                .items_center()
                .border_t_1()
                .border_color(rgb(p.line))
                .text_size(px(13.))
                .text_color(rgb(if failed { p.error } else { p.muted }))
                .child(msg)
        };
        let detail = if let Some(draft) = &data.draft {
            let mut bar = bar.child(title(if draft.id.is_none() {
                "新建便签"
            } else {
                "编辑便签"
            }));
            if let Some(id) = draft.id {
                let pinned = data.rows.iter().any(|r| r.item.id == id && r.item.pinned);
                bar = bar
                    .child(button(
                        if pinned { "取消置顶" } else { "置顶" },
                        Some(Icon::Pin),
                        if pinned { p.selected } else { p.quiet },
                        Command::Pin(id),
                        cx,
                    ))
                    .child(button(
                        "删除",
                        Some(Icon::Trash),
                        p.dismiss,
                        Command::Delete(id),
                        cx,
                    ))
            }
            bar = bar
                .when(data.save_failed, |s| {
                    s.child(button(
                        if data.discard {
                            "确认放弃"
                        } else {
                            "放弃修改"
                        },
                        None,
                        p.danger,
                        Command::DiscardDraft,
                        cx,
                    ))
                })
                .child(button(
                    "复制全文",
                    Some(Icon::Copy),
                    p.quiet,
                    Command::CopyDraft,
                    cx,
                ))
                .child(button("完成", None, p.primary, Command::Back, cx));
            pane.child(bar).child(self.editor_panel(cx))
        } else if let Some((id, content)) = &data.preview {
            let text = matches!(content, PreviewContent::Text(_));
            let bar = bar
                .child(title(if text { "文字预览" } else { "图片预览" }))
                .when(text, |s| {
                    s.child(button(
                        "转为便签",
                        None,
                        p.secondary,
                        Command::FromClip(*id),
                        cx,
                    ))
                })
                .child(button(
                    "删除",
                    Some(Icon::Trash),
                    p.dismiss,
                    Command::Delete(*id),
                    cx,
                ))
                .child(button("复制", None, p.primary, Command::Copy(*id), cx));
            let frame = div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .p(px(21.))
                .overflow_hidden();
            let body = match content {
                PreviewContent::Text(t) => frame.child(
                    div()
                        .id(("clip-text", *id as usize))
                        .size_full()
                        .overflow_y_scroll()
                        .text_size(px(15.))
                        .line_height(px(25.))
                        .child(t.clone()),
                ),
                PreviewContent::Image(im) => {
                    let size = im.size(0);
                    let (x, y) = (size.width.0 as f32, size.height.0 as f32);
                    let available_width = (f32::from(viewport.width) - 426.).max(1.);
                    let available_height = (f32::from(viewport.height) - 224.).max(1.);
                    let scale = (available_width / x).min(available_height / y);
                    frame.flex().items_center().justify_center().child(
                        img(im.clone())
                            .w(px(x * scale))
                            .h(px(y * scale))
                            .object_fit(gpui::ObjectFit::Fill),
                    )
                }
            };
            pane.child(bar).child(body).child(status("剪贴板历史"))
        } else {
            let label = if data.search_task.is_some() {
                "正在搜索…"
            } else if !data.rows.is_empty() {
                if notes {
                    "选择便签进行编辑"
                } else {
                    "选择记录查看内容"
                }
            } else if !data.queries[data.index()].buffer.value().is_empty() {
                "没有匹配的内容"
            } else if notes {
                "新建第一条便签"
            } else if !data.recording {
                "剪贴板历史已暂停"
            } else {
                "暂无记录"
            };
            pane.child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(14.))
                    .child(icon(
                        if notes { Icon::Note } else { Icon::History },
                        30.,
                        p.muted,
                    ))
                    .child(label),
            )
            .child(status("Ctrl + F 搜索 · Esc 返回"))
        };
        panel.child(sidebar).child(detail)
    }
}
