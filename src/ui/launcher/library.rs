use super::{
    super::text_field::{Field, Kind, Scrollbar},
    editor::Draft,
    *,
};
use crate::{
    clipboard,
    store::{Clip, Entry, EntryKey, Guard, Store},
};
use anyhow::{Context as _, Result, ensure};
use gpui::{RenderImage, ScrollStrategy, Stateful, UniformListScrollHandle, img, uniform_list};
use std::{collections::HashMap, ops::Range, path::PathBuf, sync::Arc};
use windows_sys::Win32::Foundation::HWND;
mod private;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Go(Section),
    Open(Filter),
    Search,
    ClearQuery,
    FinishSearch,
    Back,
    ExitPlugin,
    Toggle,
    Delete(i64),
    Clear,
    Confirm,
    Cancel,
    New,
    Edit(i64),
    Preview(i64),
    Reveal(i64),
    Account(i64),
    SaveAccount(i64),
    Conceal,
    FromClip(i64),
    Copy(i64),
    CopyDraft,
    DiscardDraft,
    Pin(i64),
}

#[derive(Clone, Copy)]
enum Confirm {
    Discard,
    Enable,
    Clear,
    Delete(i64),
}

struct Row {
    item: Entry,
    image: Option<Arc<RenderImage>>,
}

enum PreviewContent {
    Text(Box<Field>),
    Image(Arc<RenderImage>),
    Private(Guard),
}

enum Loaded {
    Public(Clip),
    Private(Guard),
}

#[derive(Clone, Copy, Default)]
struct Bookmark {
    filter: Filter,
    offset: gpui::Pixels,
    selected: Option<i64>,
}
#[derive(Default)]
pub(super) struct Library {
    bookmarks: [Option<Bookmark>; 2],
    db: Option<Store>,
    pub(super) dir: Option<PathBuf>,
    #[cfg(not(test))]
    listener: Option<clipboard::Listener>,
    pub(super) recording: bool,
    pub(super) capacity_busy: bool,
    skipped: Option<(usize, &'static str)>,
    pub(super) searching: bool,
    pub(super) queries: [Field; 2],
    pub(super) section: Section,
    pub(super) return_to: Section,
    // A scratch buffer never participates in note autosave or search.
    pub(super) tool_query: Field,
    pub(super) home_scroll: gpui::ScrollHandle,
    pub(super) workspace_scroll: gpui::ScrollHandle,
    pub(super) workspace_bar: Scrollbar,
    pub(super) workspace_horizontal_bar: Scrollbar,
    pub(super) filter: Filter,
    keys: Vec<EntryKey>,
    rows: HashMap<usize, Row>,
    scroll: [UniformListScrollHandle; 2],
    pub(super) bar: Scrollbar,
    select_after_load: Option<Bookmark>,
    confirm: Option<Confirm>,
    pub(super) draft: Option<Draft>,
    save_failed: bool,
    preview: Option<(i64, PreviewContent)>,
    revealed: Option<private::Reveal>,
    pub(super) account: Option<Box<Field>>,
    previous_account: Option<String>,
    expiry: Option<Task<()>>,
    loading: Option<Task<()>>,
    search_task: Option<Task<()>>,
    search_cache: Arc<std::sync::Mutex<crate::store::SearchCache>>,
    preview_task: Option<Task<()>>,
    preview_range: Range<usize>,
    pub(super) notice: Option<(&'static str, bool)>,
}

impl Library {
    #[cfg(all(test, feature = "visual-tests"))]
    pub(super) fn masked_preview(&self) -> bool {
        self.revealed.is_none() && matches!(self.preview, Some((_, PreviewContent::Private(_))))
    }

    #[cfg(all(test, feature = "visual-tests"))]
    pub(super) fn scrolling_notes(&self) -> bool {
        self.section == Section::Notes && self.keys.len() > 10
    }

    #[cfg(all(test, feature = "visual-tests"))]
    pub(super) fn has_clip_selection(&self) -> bool {
        matches!(&self.preview, Some((_, PreviewContent::Text(field))) if field.selected().is_some())
    }

    #[cfg(all(test, feature = "visual-tests"))]
    pub(super) fn previewing(&self) -> bool {
        self.preview.is_some()
    }

    pub(super) fn new(dir: Option<PathBuf>, prefs: &Options, cx: &mut Context<Launcher>) -> Self {
        let mut library = Self {
            dir,
            ..Default::default()
        };
        if library.connect(prefs, cx).is_err() {
            library.notice = Some(("本地数据不可用", true));
        }
        library
    }

    pub(super) fn unload(&mut self, section: Section) {
        if matches!(section, Section::Notes | Section::History) {
            let i = usize::from(section == Section::Notes);
            self.bookmarks[i] = None;
            self.queries[i] = Field::default();
            self.scroll[i] = Default::default();
        }
    }

    fn connect(&mut self, prefs: &Options, cx: &mut Context<Launcher>) -> Result<()> {
        let dir = self.dir.as_ref().context("没有本地数据目录")?;
        let db = Store::open(dir)?;
        self.db = Some(db);
        plugins::load(self, prefs, cx)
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
                self.database()?.session(),
                tx,
            )?);
            _cx.spawn(async move |view, cx| {
                while let Ok(pending) = rx.recv().await {
                    let change = std::mem::take(&mut *pending.lock().unwrap());
                    if !change.changed && change.skipped == 0 {
                        continue;
                    }
                    if view
                        .update(cx, |this, cx| {
                            let library = &mut this.library;
                            if !library.recording {
                                return;
                            }
                            library.schedule_expiry(cx);
                            if let Ok(db) = library.database() {
                                this.settings.refresh_usage(db);
                            }
                            if let Some(reason) = change.reason {
                                let n = library.skipped.map_or(0, |v| v.0);
                                library.skipped = Some((n + change.skipped, reason));
                            }
                            if change.changed
                                && library.section == Section::History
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
        for (_, row) in self.rows.drain() {
            if let Some(image) = row.image {
                cx.drop_image(image, None);
            }
        }
        self.keys.clear();
        self.preview_task = None;
        self.preview_range = 0..0;
    }

    pub(super) fn refresh(&mut self, cx: &mut Context<Launcher>) {
        if self.section.is_library() {
            self.reload(cx)
        }
    }

    fn reset_scroll(&self) {
        self.scroll[self.index()].scroll_to_item_strict(0, ScrollStrategy::Top);
    }

    fn reload(&mut self, cx: &mut Context<Launcher>) {
        self.search_task = None;
        let query = self.queries[self.index()].buffer.value().trim().to_owned();
        let filter = self.filter;
        let Some(dir) = self.dir.clone() else {
            self.notice = Some(("本地数据不可用", true));
            return;
        };
        if query.is_empty() || filter == Filter::Notes {
            self.search_cache = Default::default();
        }
        let cache = self.search_cache.clone();
        let session = self.db.as_ref().map(Store::session).unwrap_or_default();
        self.search_task = Some(cx.spawn(async move |view, cx| {
            if !query.is_empty() {
                cx.background_executor()
                    .timer(Duration::from_millis(125))
                    .await;
            }
            // Dropping this view task closes the receiver. Stop the old SQL scan
            // at the next row instead of merely hiding its eventual result.
            let (send, recv) = async_channel::bounded(2);
            cx.background_executor()
                .spawn(async move {
                    let result = Store::reader(&dir).and_then(|db| {
                        let db = db.with_session(session);
                        let mut search = cache.lock().map_err(|_| anyhow::anyhow!("搜索不可用"))?;
                        db.search(
                            filter,
                            &query,
                            &mut search,
                            || send.is_closed(),
                            |keys| {
                                let _ = send.try_send((false, Ok(keys.to_vec())));
                            },
                        )
                    });
                    let _ = send.try_send((true, result));
                })
                .detach();
            while let Ok((done, result)) = recv.recv().await {
                let _ = view.update(cx, |this, cx| {
                    let lib = &mut this.library;
                    if done {
                        lib.search_task = None;
                        lib.apply_rows(result, cx);
                    } else if lib.keys.is_empty() {
                        lib.keys = result.unwrap_or_default();
                    }
                    cx.notify();
                });
                if done {
                    break;
                }
            }
        }));
    }

    fn queue_previews(&mut self, range: Range<usize>, cx: &mut Context<Launcher>) {
        if self.preview_task.is_some() && self.preview_range == range {
            return;
        }
        let Some(dir) = self.dir.clone() else { return };
        let filter = self.filter;
        let pending: Vec<_> = range
            .clone()
            .filter(|i| !self.rows.contains_key(i))
            .map(|i| (i, self.keys[i].id))
            .collect();
        if pending.is_empty() {
            return;
        }
        self.preview_range = range;
        let session = self.db.as_ref().map(Store::session).unwrap_or_default();
        self.preview_task = Some(cx.spawn(async move |view, cx| {
            let rows = cx
                .background_executor()
                .spawn(async move {
                    let db = Store::reader(&dir).ok().map(|db| db.with_session(session));
                    pending
                        .into_iter()
                        .map(|(i, id)| {
                            let item = db
                                .as_ref()
                                .and_then(|db| db.preview(filter, id).ok())
                                .unwrap_or_else(|| Entry {
                                    title: "无法读取此记录".into(),
                                    time: String::new(),
                                    thumbnail: None,
                                    protected: false,
                                });
                            (i, id, item)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                let lib = &mut this.library;
                lib.preview_task = None;
                for (i, id, mut item) in rows {
                    if lib.filter == filter && lib.keys.get(i).is_some_and(|key| key.id == id) {
                        let image = item
                            .thumbnail
                            .take()
                            .map(super::super::overlay::render_bitmap);
                        lib.rows.insert(i, Row { item, image });
                    }
                }
                cx.notify();
            });
        }));
    }

    fn apply_rows(&mut self, result: Result<Vec<EntryKey>>, cx: &mut Context<Launcher>) {
        self.release_rows(cx);
        match result {
            Ok(keys) => {
                self.keys = keys;
                self.open_selection(cx);
            }
            Err(_) => {
                self.select_after_load = None;
                self.notice = Some(("无法读取本地数据，请检查目录权限", true));
            }
        }
    }

    fn open_selection(&mut self, cx: &mut Context<Launcher>) {
        let Some(bookmark) = self.select_after_load.take() else {
            return;
        };
        // An asynchronous query can render an empty list before its keys arrive.
        // Restore the offset here, after GPUI has clamped that empty frame to zero.
        self.scroll[self.index()]
            .0
            .borrow()
            .base_handle
            .set_offset(gpui::point(px(0.), bookmark.offset));
        let Some(key) = bookmark
            .selected
            .and_then(|id| self.keys.iter().find(|k| k.id == id))
            .or_else(|| self.keys.first())
        else {
            return;
        };
        let id = key.id;
        let result = if self.filter == Filter::Notes {
            self.database().and_then(|db| db.note(id)).map(|text| {
                self.draft = Some(Draft::new(Some(id), &text));
            })
        } else {
            self.clear_preview(cx);
            self.load(id, None, cx)
        };
        if result.is_err() {
            self.notice = Some(("无法打开此记录", true));
        }
    }

    // Decode only the selected full-size entry. Dropping the task when navigating
    // away also prevents a late result from overwriting a newer copy.
    fn load(&mut self, id: i64, copy_to: Option<HWND>, cx: &mut Context<Launcher>) -> Result<()> {
        let dir = self.dir.clone().context("没有数据目录")?;
        let preview = copy_to.is_none();
        let session = self.database()?.session();
        self.notice = Some((
            if preview {
                "正在加载预览…"
            } else {
                "正在复制…"
            },
            false,
        ));
        self.loading = Some(cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let db = Store::reader(&dir)?.with_session(session);
                    if let Some(guard) = db.guard(id)? {
                        return Ok(Loaded::Private(guard));
                    }
                    let mut clip = db.clip(id)?;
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
                    Ok::<_, anyhow::Error>(Loaded::Public(clip))
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                let data = &mut this.library;
                data.notice = match result {
                    Ok(Loaded::Private(guard)) => {
                        data.preview = Some((id, PreviewContent::Private(guard)));
                        None
                    }
                    Ok(Loaded::Public(clip)) if preview => {
                        let content = match clip {
                            Clip::Image(image) => {
                                PreviewContent::Image(super::super::overlay::render_bitmap(image))
                            }
                            Clip::Text(text) => {
                                PreviewContent::Text(Box::new(Field::preview(text)))
                            }
                        };
                        data.preview = Some((id, content));
                        None
                    }
                    Ok(Loaded::Public(clip)) => {
                        Some(data.copy_entry(id, copy_to.unwrap(), clip, cx))
                    }
                    Err(_) => Some(("无法读取此记录，请刷新列表", true)),
                };
                cx.notify();
            });
        }));
        Ok(())
    }

    fn copy_entry(
        &mut self,
        id: i64,
        owner: HWND,
        clip: Clip,
        cx: &mut Context<Launcher>,
    ) -> (&'static str, bool) {
        if clipboard::replay(owner, clip).is_err() {
            return ("复制失败，请重试", true);
        }
        if self.recording {
            match self.database().and_then(|db| db.reuse(id)) {
                Ok(true) => {
                    self.reset_scroll();
                    self.reload(cx);
                    return ("已复制，原记录已排到最前", false);
                }
                Err(_) => return ("已复制，但无法更新历史记录", true),
                Ok(false) => {}
            }
        }
        ("已复制到剪贴板", false)
    }

    pub(super) fn has_history(&self) -> bool {
        self.temporary_count() > 0
            || self
                .database()
                .and_then(|db| db.excess(0))
                .is_ok_and(|n| n > 0)
    }

    pub(super) fn confirmation(&self) -> prompts::Confirmation {
        let confirm = self.confirm.expect("pending library action");
        let notes = self.filter == Filter::Notes;
        let (title, text, action, danger) = match confirm {
            Confirm::Discard => (
                "放弃未保存的修改？",
                "本次未能保存的内容将丢失。已保存的便签不受影响。".into(),
                "放弃修改",
                true,
            ),
            Confirm::Enable => (
                "开启剪贴板历史？",
                format!(
                    "本机加密保存文字 {} 条、图片 {} 条。识别出的验证码暂存 3 分钟，密码和令牌暂存 15 分钟。识别可能遗漏，复制敏感内容前请暂停。",
                    self.limit(),
                    self.database()
                        .and_then(|db| db.category_usage(true))
                        .map_or(100, |u| u.limit)
                ),
                "开启记录",
                false,
            ),
            Confirm::Clear => (
                "清空全部剪贴板历史？",
                "删除所有历史记录，保留便签和系统剪贴板内容。此操作无法撤销。".into(),
                "确认清空",
                true,
            ),
            Confirm::Delete(_) => (
                if notes {
                    "删除这条便签？"
                } else {
                    "删除这条记录？"
                },
                "删除后无法恢复。".into(),
                "确认删除",
                true,
            ),
        };
        (title.into(), text, action.into(), danger)
    }

    pub(super) fn confirming(&self) -> bool {
        self.confirm.is_some()
    }
    pub(super) fn limit(&self) -> i64 {
        self.database()
            .and_then(Store::limit)
            .unwrap_or(crate::store::HISTORY_LIMIT)
    }
    pub(super) fn after_trim(&mut self, clear: bool, cx: &mut Context<Launcher>) {
        if clear {
            self.skipped = None;
            self.expiry = None;
        }
        self.search_cache = Default::default();
        if self.section == Section::History {
            self.clear_preview(cx);
            self.release_rows(cx);
            self.reload(cx);
        }
    }
    pub(super) fn set_limit(
        &mut self,
        limit: i64,
        approved: i64,
        cx: &mut Context<Launcher>,
    ) -> Result<LimitChange> {
        let change = self
            .db
            .as_mut()
            .context("本地数据不可用")?
            .set_limit(limit, approved)?;
        if matches!(change, LimitChange::Applied(n) if n > 0) && self.section == Section::History {
            self.clear_preview(cx);
            self.reload(cx)
        }
        Ok(change)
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
            self.expiry = None;
            self.conceal();
            if self.section == Section::History {
                self.clear_preview(cx);
                self.release_rows(cx);
                self.reload(cx);
            }
        }
        Ok(())
    }
    fn index(&self) -> usize {
        usize::from(self.filter == Filter::Notes)
    }
    pub(super) fn query_mut(&mut self) -> &mut Field {
        if self.section == Section::Home {
            return &mut self.tool_query;
        }
        let n = self.index();
        &mut self.queries[n]
    }
    pub(super) fn input(&self) -> Option<&Field> {
        if self.account.is_some() {
            self.account.as_deref()
        } else if self.searching {
            Some(if self.section == Section::Home {
                &self.tool_query
            } else {
                &self.queries[self.index()]
            })
        } else {
            self.draft.as_ref().map(|d| &d.field)
        }
    }
    pub(super) fn input_mut(&mut self) -> Option<&mut Field> {
        if self.account.is_some() {
            self.account.as_deref_mut()
        } else if self.searching {
            Some(self.query_mut())
        } else {
            self.draft.as_mut().map(|d| &mut d.field)
        }
    }
    // A read-only preview receives pointer selection, never text input or IME.
    pub(super) fn pointer_field_mut(&mut self) -> Option<&mut Field> {
        if self.section == Section::History && !self.searching && self.account.is_none() {
            if let Some((_, PreviewContent::Text(field))) = &mut self.preview {
                return Some(field);
            }
            return None;
        }
        self.input_mut()
    }

    pub(super) fn clear_clip_selection(&mut self) {
        if let Some((_, PreviewContent::Text(field))) = &mut self.preview {
            field.clear_selection();
        }
    }

    fn selected_clip(&self, id: i64) -> Option<&str> {
        match &self.preview {
            Some((current, PreviewContent::Text(field))) if *current == id => field.selected(),
            _ => None,
        }
    }

    pub(super) fn composing(&self) -> bool {
        self.input().is_some_and(|d| d.buffer.marked.is_some())
    }
    pub(super) fn query_changed(&mut self, cx: &mut Context<Launcher>) {
        self.search_task = None;
        self.query_mut().reveal = true;
        if self.section == Section::Home {
            self.home_scroll.set_offset(gpui::Point::default());
            return;
        }
        if self.composing() {
            return;
        }
        self.select_after_load = None;
        self.reset_scroll();
        self.notice = None;
        self.clear_preview(cx);
        self.draft = None;
        self.release_rows(cx);
        self.reload(cx);
    }
    fn clear_preview(&mut self, cx: &mut Context<Launcher>) {
        self.conceal();
        self.loading = None;
        if let Some((_, PreviewContent::Image(img))) = self.preview.take() {
            cx.drop_image(img, None)
        }
    }
    fn execute(
        &mut self,
        cmd: Command,
        prefs: &Options,
        w: &mut Window,
        cx: &mut Context<Launcher>,
    ) -> Result<()> {
        use Command::*;
        if self.confirm.is_some() && !matches!(cmd, Cancel | Back | Confirm) {
            return Ok(());
        }
        let edited = self
            .draft
            .as_ref()
            .is_some_and(|d| d.field.buffer.value() != d.saved);
        if !matches!(cmd, DiscardDraft | CopyDraft)
            && !matches!(self.confirm, Some(self::Confirm::Discard))
        {
            ensure!(!self.composing(), "请先完成输入法选词");
            self.flush()?;
        }
        self.searching = false;
        self.notice = None;
        if !matches!(cmd, Reveal(_) | SaveAccount(_)) {
            self.conceal();
        }
        if self.section.is_library() && matches!(cmd, Go(_) | Back | ExitPlugin | New | FromClip(_))
        {
            self.bookmarks[self.index()] = Some(Bookmark {
                filter: self.filter,
                offset: self.scroll[self.index()].0.borrow().base_handle.offset().y,
                selected: self
                    .draft
                    .as_ref()
                    .and_then(|d| d.id)
                    .or_else(|| self.preview.as_ref().map(|(id, _)| *id)),
            });
        }
        let notes = self.filter == Filter::Notes;
        self.select_after_load = None;
        match cmd {
            Conceal => return Ok(()),
            Reveal(id) => return self.show_private(id, w, cx),
            Account(id) => {
                if matches!(&self.preview, Some((current, content)) if *current == id &&
                    matches!(content, PreviewContent::Text(_) | PreviewContent::Private(Guard { can_label: true, .. })))
                {
                    self.previous_account = self.database()?.account(id)?;
                    self.account = Some(Box::default());
                }
                return Ok(());
            }
            SaveAccount(id) => return self.save_account(id, cx),
            Back if self.confirm.is_some() => self.confirm = None,
            Back if self.draft.is_some() || self.preview.is_some() => {
                self.draft = None;
                self.clear_preview(cx)
            }
            Go(section) if section.is_library() => {
                self.clear_preview(cx);
                self.draft = None;
                self.section = section;
                let slot = usize::from(section == Section::Notes);
                let cursor = self.bookmarks[slot].unwrap_or(Bookmark {
                    filter: if section == Section::Notes {
                        Filter::Notes
                    } else {
                        Filter::All
                    },
                    ..Default::default()
                });
                self.filter = cursor.filter;
                self.release_rows(cx);
                if self.db.is_none() {
                    self.connect(prefs, cx)?
                }
                self.select_after_load = Some(cursor);
            }
            Go(_) | Back | ExitPlugin => {
                self.clear_preview(cx);
                self.draft = None;
                self.section = if let Go(section) = cmd {
                    section
                } else if !matches!(self.section, Section::Home | Section::Market) {
                    self.return_to
                } else {
                    Section::Home
                };
                // Returning from a plugin restores the results. Visiting the market
                // starts a new list so an old query cannot hide a new installation.
                if matches!(cmd, Go(Section::Home | Section::Market)) {
                    self.tool_query = Field::default();
                    self.home_scroll.set_offset(gpui::Point::default());
                }
                self.search_task = None;
                self.search_cache = Default::default();
                self.release_rows(cx);
                return Ok(());
            }
            Search => {
                self.clear_clip_selection();
                self.searching = true;
                let d = self.query_mut();
                d.buffer.select(0..d.buffer.value().len());
                return Ok(());
            }
            ClearQuery => {
                *self.query_mut() = Field::default();
                self.query_changed(cx);
                return Ok(());
            }
            FinishSearch => {
                self.select_after_load = Some(Bookmark {
                    filter: self.filter,
                    ..Default::default()
                });
            }
            Open(filter) => {
                self.clear_preview(cx);
                self.draft = None;
                self.filter = filter;
                self.reset_scroll();
                self.release_rows(cx);
                self.select_after_load = Some(Bookmark {
                    filter: self.filter,
                    ..Default::default()
                });
            }
            DiscardDraft => {
                self.confirm = Some(self::Confirm::Discard);
                return Ok(());
            }
            Toggle if self.recording => {
                self.set_recording(false, cx)?;
                self.notice = Some(("已暂停，已清除暂存项，已存历史仍保留", false))
            }
            Toggle => self.confirm = Some(self::Confirm::Enable),
            Clear => self.confirm = Some(self::Confirm::Clear),
            Delete(id) => self.confirm = Some(self::Confirm::Delete(id)),
            Cancel => self.confirm = None,
            Confirm => match self.confirm.take() {
                Some(self::Confirm::Discard) => {
                    self.draft = None;
                    self.save_failed = false;
                }
                Some(self::Confirm::Enable) => {
                    self.set_recording(true, cx)?;
                    self.notice = Some(("已开启，仅记录之后复制的内容", false))
                }
                Some(self::Confirm::Clear) => {
                    self.change_history(None, cx)?;
                    return Ok(());
                }
                Some(self::Confirm::Delete(id)) => {
                    self.database()?.delete(notes, id)?;
                    self.search_cache = Default::default();
                    self.draft = None;
                    self.clear_preview(cx);
                    self.notice = Some(("已删除", false))
                }
                None => return Ok(()),
            },
            Pin(id) => self.database()?.toggle_pin(id)?,
            New | Edit(_) | FromClip(_) => {
                if self.db.is_none() {
                    self.connect(prefs, cx)?
                }
                let (id, text) = match cmd {
                    Edit(id) => (Some(id), self.database()?.note(id)?),
                    FromClip(id) => {
                        ensure!(
                            matches!(&self.preview, Some((current, PreviewContent::Text(_))) if *current == id)
                        );
                        let text = if let Some(selection) = self.selected_clip(id) {
                            selection.to_owned()
                        } else if let Clip::Text(text) = self.database()?.clip(id)? {
                            text
                        } else {
                            return Ok(());
                        };
                        if text.len() > crate::annotation::text::MAX_BYTES {
                            self.notice = Some((
                                "文字超过便签的 64 KiB 上限，原记录已保留，请选取部分文字",
                                true,
                            ));
                            return Ok(());
                        }
                        let id = self.database()?.save_note(None, &text)?;
                        (Some(id), text)
                    }
                    _ => (None, String::new()),
                };
                self.clear_preview(cx);
                self.section = Section::Notes;
                self.filter = Filter::Notes;
                if !matches!(cmd, Edit(_)) {
                    *self.query_mut() = Field::default();
                    self.reset_scroll();
                    self.release_rows(cx);
                }
                self.draft = Some(Draft::new(id, &text));
                if matches!(cmd, Edit(_)) && !edited {
                    return Ok(());
                }
            }
            Preview(id) => {
                self.clear_preview(cx);
                return self.load(id, None, cx);
            }
            Copy(id) => {
                if matches!(&self.preview, Some((current, PreviewContent::Private(_))) if *current == id)
                {
                    return self.copy_private(id, w, cx);
                }
                if let Some((current, PreviewContent::Text(field))) = &self.preview
                    && *current == id
                    && let Some(selection) = field.selected()
                    && selection.len() < field.buffer.value().len()
                {
                    clipboard::copy(native::hwnd(w), Clip::Text(selection.to_owned()))?;
                    self.notice = Some(("已复制选中文字", false));
                    return Ok(());
                }
                return self.load(id, Some(native::hwnd(w)), cx);
            }
            CopyDraft => {
                let text = self
                    .draft
                    .as_ref()
                    .context("便签不可用")?
                    .field
                    .buffer
                    .value()
                    .to_owned();
                ensure!(!text.is_empty());
                clipboard::copy(native::hwnd(w), Clip::Text(text))?;
                self.notice = Some(("已复制到剪贴板", false));
                return Ok(());
            }
        }
        if matches!(cmd, FinishSearch) {
            if self.search_task.is_none() {
                self.open_selection(cx);
            }
        } else {
            self.reload(cx);
        }
        Ok(())
    }

    pub(super) fn flush(&mut self) -> Result<()> {
        if let Some(draft) = self.draft.as_mut() {
            ensure!(draft.field.buffer.marked.is_none(), "请先完成输入法选词");
            let text = draft.field.buffer.value();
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
        let target = match cmd {
            Command::Go(section) => Some(section),
            Command::New | Command::FromClip(_) => Some(Section::Notes),
            _ => None,
        };
        if target
            .and_then(plugins::for_section)
            .is_some_and(|p| !p.enabled(&self.prefs))
        {
            return;
        }
        if self.settings.visible {
            self.leave_settings(w, cx);
            if matches!(cmd, Command::Go(section) if self.library.section == section && section != Section::Home)
            {
                return;
            }
        }
        self.guide = false;
        w.focus(&self.focus, cx);
        if matches!(cmd, Command::Back)
            && self.library.section == Section::Market
            && self.market.viewing_history()
        {
            self.leave_history(w, cx);
            return;
        }
        let previous = self.library.section;
        let failed = self.library.execute(cmd, &self.prefs, w, cx).is_err();
        if self.library.confirming() {
            self.prompt = Some(Prompt::Confirm);
        }
        if previous != self.library.section {
            if previous == Section::Viewer {
                self.viewer.clear(cx);
            }
            self.library.return_to = Section::Home;
        }
        if !failed && matches!(cmd, Command::Go(Section::Market)) {
            self.enter_market();
        }
        if failed {
            self.library.notice = Some((
                match cmd {
                    Command::Copy(_) | Command::CopyDraft => "复制失败，请重试",
                    Command::Back | Command::ExitPlugin => "便签未保存，请完成输入或复制备份",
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
        if self.library.account.is_some() {
            if !e.is_held && !self.library.composing() && matches!(key, "enter" | "escape") {
                if key == "escape" {
                    self.library_command(Command::Conceal, w, cx);
                } else if let Some(id) = self.library.account_target() {
                    self.library_command(Command::SaveAccount(id), w, cx);
                }
            } else {
                self.editor_key(e, w, cx);
            }
            return;
        }
        if key == "tab" {
            if self.library.section == Section::Home && !self.library.composing() {
                self.library.searching = false;
                cx.notify();
            }
            if mods.shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
            return;
        }
        if key == "f"
            && mods.control
            && (self.library.section.is_library() || self.library.section == Section::Home)
        {
            self.library_command(Command::Search, w, cx);
            return;
        }
        if self.library.section == Section::Home
            && key == "f1"
            && !e.is_held
            && !self.library.composing()
        {
            self.start(w, cx);
            return;
        }
        if self.library.section == Section::Home
            && matches!(key, "pageup" | "pagedown")
            && !self.library.composing()
        {
            let scroll = &self.library.home_scroll;
            let height = scroll.bounds().size.height;
            let step = if key == "pageup" { height } else { -height };
            let y = (scroll.offset().y + step).clamp(-scroll.max_offset().y, px(0.));
            scroll.set_offset(gpui::point(px(0.), y));
            cx.notify();
            return;
        }
        if self.library.input().is_some() && self.focus.is_focused(w) {
            self.editor_key(e, w, cx);
            return;
        }
        if e.is_held {
            return;
        }
        if !self.library.searching
            && let Some((id, content)) = &mut self.library.preview
        {
            match (key, content) {
                ("c", _) if mods.control => {
                    let id = *id;
                    self.library_command(Command::Copy(id), w, cx);
                    return;
                }
                ("a", PreviewContent::Text(field)) if mods.control => {
                    field.select_all();
                    self.library.notice = None;
                    cx.notify();
                    return;
                }
                ("escape", PreviewContent::Text(field)) if field.selected().is_some() => {
                    field.clear_selection();
                    self.library.notice = None;
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        match key {
            "escape" if self.library.revealed.is_some() => {
                self.library_command(Command::Conceal, w, cx)
            }
            "up" | "down"
                if self.library.section == Section::History && !self.library.searching =>
            {
                let data = &self.library;
                let i = data
                    .preview
                    .as_ref()
                    .and_then(|(id, _)| data.keys.iter().position(|k| k.id == *id));
                let i = i.map_or(0, |i| {
                    if key == "up" {
                        i.saturating_sub(1)
                    } else {
                        i + 1
                    }
                });
                if let Some(entry) = data.keys.get(i) {
                    data.scroll[0].scroll_to_item(i, ScrollStrategy::Nearest);
                    self.library_command(Command::Preview(entry.id), w, cx);
                }
            }
            "escape" if self.library.section == Section::Home => {
                self.library_command(Command::ClearQuery, w, cx)
            }
            "escape" => self.library_command(Command::Back, w, cx),
            "pageup" | "pagedown" | "home" | "end" if self.library.section.is_library() => {
                let scroll = &self.library.scroll[self.library.index()]
                    .0
                    .borrow()
                    .base_handle;
                let height = scroll.bounds().size.height;
                let limit = scroll.max_offset().y;
                let offset = match key {
                    "pageup" => scroll.offset().y + height,
                    "pagedown" => scroll.offset().y - height,
                    "home" => px(0.),
                    _ => -limit,
                };
                scroll.set_offset(gpui::point(px(0.), offset.clamp(-limit, px(0.))));
                cx.notify();
            }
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
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .h(px(COMPACT))
        .px(px(if matches!(cmd, Command::Open(_)) {
            6.
        } else if glyph.is_some() {
            7.
        } else {
            11.
        }))
        .rounded(px(8.))
        .text_size(px(13.))
        .action_button(
            style,
            11,
            cx.listener(move |this, _, w, cx| this.library_command(cmd, w, cx)),
        )
        .when_some(glyph, |s, g| {
            s.child(icon(g, 18., style.fg))
                .when(style.enabled(), |s| s.help_tip(label))
        })
        .when(glyph.is_none(), |s| s.child(label))
}

impl Launcher {
    fn entry_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let p = palette(cx);
        let data = &mut self.library;
        let notes = data.filter == Filter::Notes;
        // GPUI measures row zero separately. Do not evict the viewport during that pass.
        if range != (0..1) || data.keys.len() == 1 {
            data.queue_previews(range.clone(), cx);
            let keep = range.start.saturating_sub(6)..range.end + 6;
            data.rows.retain(|i, row| {
                let retained = *i == 0 || keep.contains(i);
                if !retained && let Some(image) = row.image.take() {
                    cx.drop_image(image, None);
                }
                retained
            });
        }
        range
            .map(|i| {
                let key = data.keys[i];
                let id = key.id;
                let Some(row) = data.rows.get(&i) else {
                    return div()
                        .h(px(53.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .text_color(rgb(p.muted))
                        .child("…");
                };
                let item = &row.item;
                let active = if notes {
                    data.draft.as_ref().and_then(|d| d.id) == Some(id)
                } else {
                    data.preview.as_ref().is_some_and(|(i, _)| *i == id)
                };
                let mut stamp = div()
                    .size(px(36.))
                    .flex_none()
                    .rounded(px(CONTROL_RADIUS))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(if notes { p.warning_bg } else { p.stage }));
                stamp = if let Some(im) = &row.image {
                    stamp.child(img(im.clone()).size(px(36.)).rounded(px(8.)))
                } else if notes {
                    stamp.child(icon(Icon::Note, 19., p.warning))
                } else if item.protected {
                    stamp.child(icon(Icon::Shield, 18., p.warning))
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
                div().h(px(53.)).child(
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
                        .on_click(
                            cx.listener(move |this, _, w, cx| this.library_command(cmd, w, cx)),
                        )
                        .child(stamp)
                        .child(title)
                        .when(key.pinned, |s| s.child(icon(Icon::Pin, 16., p.warning))),
                )
            })
            .collect()
    }

    pub(super) fn library_panel(
        &mut self,
        plugin: &plugins::Plugin,
        viewport: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let panel = div().flex().flex_1().min_w_0().min_h_0();
        let notes = self.library.filter == Filter::Notes;
        let top = div().flex().items_center();
        let top = if notes {
            top.child(button("新建便签", None, p.primary, Command::New, cx))
        } else {
            let recording = self.library.recording;
            top.child(button(
                if recording {
                    "暂停记录"
                } else {
                    "开启记录"
                },
                None,
                if recording { p.secondary } else { p.primary },
                Command::Toggle,
                cx,
            ))
        };
        let page = self.plugin_frame(plugin, top, cx);
        let field = self.field(true, cx);
        let data = &mut self.library;
        let search = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(COMPACT))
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
            .h(px(COMPACT))
            .gap(px(3.))
            .text_size(px(12.))
            .text_color(rgb(p.muted));
        if notes {
            tabs = tabs.child("置顶优先 · 按编辑时间排列")
        } else {
            for (label, f) in [
                ("全部", Filter::All),
                ("文字", Filter::Text),
                ("代码", Filter::Code),
                ("链接", Filter::Links),
                ("图片", Filter::Images),
                ("隐私", Filter::Private),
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
        if notes {
            tabs = tabs
                .child(div().flex_1())
                .child(format!("{} 条", data.keys.len()));
        }
        let scroll = &data.scroll[data.index()];
        let list = div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .pr(px(12.))
            .child(
                uniform_list(
                    ("entries", data.filter as usize),
                    data.keys.len(),
                    cx.processor(Self::entry_rows),
                )
                .track_scroll(scroll)
                .size_full(),
            )
            .child(data.bar.render(scroll.0.borrow().base_handle.clone(), p));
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
        if notes {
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
                .child(format!(
                    "{} · {} 条",
                    if data.recording {
                        "正在记录"
                    } else {
                        "已暂停"
                    },
                    data.keys.len()
                ));
        }
        bottom = bottom.child(div().flex_1()).when_else(
            notes,
            |s| s.child(compact_keycap(&self.prefs.keys[5], p)),
            |s| {
                s.child(button(
                    "清空历史",
                    None,
                    p.available(p.dismiss, !data.capacity_busy && data.has_history()),
                    Command::Clear,
                    cx,
                ))
            },
        );
        let sidebar = div()
            .flex()
            .flex_col()
            .w(px(270.))
            .flex_none()
            .pr(px(16.))
            .gap(px(8.))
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
            .rounded(px(PANEL_RADIUS))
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
            let (msg, mut failed) = data.notice.unwrap_or((normal, false));
            let msg = if !notes
                && data.notice.is_none()
                && let Some((count, reason)) = data.skipped
            {
                failed = true;
                format!("本次已跳过 {count} 条，最近原因：{reason}")
            } else {
                msg.to_owned()
            };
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
        let target = data.account_target();
        #[cfg(test)]
        crate::ui::smoke::PRIVATE_VISIBLE
            .store(data.revealed.is_some(), std::sync::atomic::Ordering::SeqCst);
        let detail = if let Some(field) = &mut data.account {
            let id = data.preview.as_ref().unwrap().0;
            let message = if data.previous_account.as_deref() == Some(field.buffer.value().trim()) {
                "备注未更改"
            } else if !field.buffer.value().is_empty() && target.is_none() {
                "请填写单行备注，最多 128 字节"
            } else if id < 0 {
                "备注仅随本条暂存，复制时不包含备注"
            } else {
                "原记录仍在本机加密保存，保存后隐藏原文并停止全文检索"
            };
            pane.child(
                bar.child(title("标为密码 · 账号备注"))
                    .child(button("取消", None, p.secondary, Command::Conceal, cx))
                    .child(button(
                        "保存",
                        None,
                        p.available(p.primary, target.is_some()),
                        Command::SaveAccount(id),
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .p(px(20.))
                    .child(div().h(px(44.)).child(field.render(
                        Kind::Account,
                        true,
                        &self.focus,
                        cx,
                    ))),
            )
            .child(status(message))
        } else if let Some(draft) = &data.draft {
            let mut bar = bar.child(title(if draft.id.is_none() {
                "新建便签"
            } else {
                "编辑便签"
            }));
            if let Some(id) = draft.id {
                let pinned = data
                    .keys
                    .iter()
                    .take_while(|k| k.pinned)
                    .any(|k| k.id == id);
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
                        "放弃修改",
                        None,
                        p.danger,
                        Command::DiscardDraft,
                        cx,
                    ))
                })
                .child(button(
                    "复制全文",
                    Some(Icon::Copy),
                    p.available(p.quiet, !draft.field.buffer.value().is_empty()),
                    Command::CopyDraft,
                    cx,
                ))
                .child(button(
                    "完成",
                    None,
                    p.available(p.primary, draft.can_finish()),
                    Command::Back,
                    cx,
                ));
            pane.child(bar).child(self.editor_panel(cx))
        } else if let Some((id, PreviewContent::Private(guard))) = &data.preview {
            let shown = data.revealed.is_some();
            let bar = bar
                .child(title("隐私预览"))
                .child(button(
                    "删除",
                    Some(Icon::Trash),
                    p.dismiss,
                    Command::Delete(*id),
                    cx,
                ))
                .child(if shown {
                    button("隐藏", None, p.secondary, Command::Conceal, cx)
                } else {
                    button("显示 10 秒", None, p.secondary, Command::Reveal(*id), cx)
                })
                .child(button(
                    if *id < 0 {
                        "复制一次"
                    } else {
                        "复制原文"
                    },
                    None,
                    p.primary,
                    Command::Copy(*id),
                    cx,
                ));
            let frame = div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_hidden()
                .p(px(12.));
            let panel =
                if let Some(reveal) = &mut data.revealed {
                    frame.child(reveal.field.render(Kind::Preview, false, &self.focus, cx))
                } else {
                    frame
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .child(icon(Icon::Shield, 30., p.accent))
                        .child(format!("{}  ·  ••••••", guard.label))
                        .child(div().text_size(px(13.)).text_color(rgb(p.muted)).child(
                            if *id < 0 {
                                "仅在内存中暂存，复制成功后移除"
                            } else {
                                "本机加密保存，原文不参与搜索"
                            },
                        ))
                        .when(guard.can_label, |s| {
                            s.child(button(
                                if guard.has_account {
                                    "更改账号备注"
                                } else {
                                    "补录账号"
                                },
                                None,
                                p.secondary,
                                Command::Account(*id),
                                cx,
                            ))
                        })
                };
            pane.child(bar).child(panel).child(status(if shown {
                "切换记录、离开窗口或按 Esc 会立即隐藏"
            } else {
                "Ctrl + C 复制原文 · 30 秒后尝试清除剪贴板副本"
            }))
        } else if let Some((id, content)) = &mut data.preview {
            let text = matches!(content, PreviewContent::Text(_));
            let selected = matches!(content, PreviewContent::Text(t) if t.selected().is_some());
            let bar = bar
                .child(title(if text { "文字预览" } else { "图片预览" }))
                .when(text, |s| {
                    s.child(button(
                        "标为密码并补录账号",
                        Some(Icon::Shield),
                        p.quiet,
                        Command::Account(*id),
                        cx,
                    ))
                })
                .when(text && plugins::NOTES.enabled(&self.prefs), |s| {
                    s.child(button(
                        if selected {
                            "选段转为便签"
                        } else {
                            "转为便签"
                        },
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
                .child(button(
                    if selected {
                        "复制选中"
                    } else if text {
                        "复制全文"
                    } else {
                        "复制"
                    },
                    None,
                    p.primary,
                    Command::Copy(*id),
                    cx,
                ));
            let frame = div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .p(px(21.))
                .overflow_hidden();
            let body = match content {
                PreviewContent::Private(_) => unreachable!(),
                PreviewContent::Text(field) => {
                    frame
                        .p(px(12.))
                        .child(field.render(Kind::Preview, false, &self.focus, cx))
                }
                PreviewContent::Image(im) => {
                    let size = im.size(0);
                    let (x, y) = (size.width.0 as f32, size.height.0 as f32);
                    let available_width = (f32::from(viewport.width) - 358.).max(1.);
                    let available_height = (f32::from(viewport.height) - 216.).max(1.);
                    let scale = (available_width / x).min(available_height / y);
                    frame.flex().items_center().justify_center().child(
                        img(im.clone())
                            .w(px(x * scale))
                            .h(px(y * scale))
                            .object_fit(gpui::ObjectFit::Fill),
                    )
                }
            };
            pane.child(bar).child(body).child(status(if selected {
                "Ctrl + C 复制选中内容  ·  Esc 取消选择"
            } else if text {
                "Ctrl + C 复制全文  ·  拖动选取文字  ·  Ctrl + A 全选"
            } else {
                "Ctrl + C 复制图片"
            }))
        } else {
            let label = if data.search_task.is_some() {
                if data.queries[data.index()].buffer.value().trim().is_empty() {
                    "正在加载…"
                } else {
                    "正在搜索…"
                }
            } else if !data.keys.is_empty() {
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
                "剪贴板记录已关闭"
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
                    .gap(px(16.))
                    .child(icon(
                        if notes { Icon::Note } else { Icon::History },
                        30.,
                        p.muted,
                    ))
                    .child(label),
            )
            .child(status("Ctrl + F 搜索 · Esc 返回"))
        };
        page.child(panel.child(sidebar).child(detail))
    }
}
