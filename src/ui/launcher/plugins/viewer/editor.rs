//! Non-destructive editing inside the viewer. One outstanding preview job at a time.
mod panel;
use super::*;
use crate::{
    geometry::{Point, Rect},
    selection::{Hit, Selection},
    viewer::{
        Region,
        edit::{Edits, Preview},
    },
};
use gpui::{Bounds, MouseUpEvent, Pixels, RenderImage};
use std::{cell::Cell, collections::VecDeque, rc::Rc};

pub(in crate::ui::launcher) enum Leave {
    View,
    Incoming,
    Quit,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Back,
    Save,
    Undo,
    Redo,
    Reset,
    Rotate,
    Flip(bool),
    Crop(Option<(u32, u32)>),
    Level(usize, i16),
    Filter([i16; 3]),
    Nudge(i32, i32, bool),
}

struct History {
    original: Edits,
    now: Edits,
    undo: VecDeque<Edits>,
    redo: Vec<Edits>,
}

impl History {
    fn new(pic: &Picture) -> Self {
        let now = Edits::new(pic);
        let mut original = now;
        // The quick rotate action in the viewer is already baked into its buffer.
        for _ in pic.turns..4 {
            original.rotate();
        }
        Self {
            now,
            original,
            undo: Default::default(),
            redo: vec![],
        }
    }

    fn changed(&self) -> bool {
        self.now != self.original
    }

    fn record(&mut self, before: Edits) {
        if before != self.now {
            if self.undo.len() == 50 {
                self.undo.pop_front();
            }
            self.undo.push_back(before);
            self.redo.clear();
        }
    }

    fn apply(&mut self, action: Action) {
        let before = self.now;
        let e = &mut self.now;
        match action {
            Action::Undo => {
                if let Some(prev) = self.undo.pop_back() {
                    self.redo.push(before);
                    *e = prev;
                }
                return;
            }
            Action::Redo => {
                if let Some(next) = self.redo.pop() {
                    self.undo.push_back(before);
                    *e = next;
                }
                return;
            }
            Action::Reset => *e = self.original,
            Action::Rotate => e.rotate(),
            Action::Flip(vertical) => e.flip(vertical),
            Action::Crop(ratio) => e.crop = e.centered(ratio),
            Action::Level(i, by) => e.levels[i] = (e.levels[i] + by).clamp(-100, 100),
            Action::Filter(levels) => e.levels = levels,
            Action::Nudge(x, y, resize) => {
                let mut selection = selection(*e);
                if selection.nudge(x, y, resize) {
                    e.crop = region(selection.chosen.unwrap());
                }
            }
            Action::Save | Action::Back => return,
        }
        self.record(before);
    }
}

type Track = Rc<Cell<Bounds<Pixels>>>;
type Position = gpui::Point<Pixels>;

fn region(r: Rect) -> Region {
    Region {
        x: r.x as u32,
        y: r.y as u32,
        w: r.width() as u32,
        h: r.height() as u32,
    }
}

fn selection(edits: Edits) -> Selection {
    let (w, h) = edits.size();
    let mut s = Selection::new(Rect::new(0, 0, w as i32, h as i32), Point::default());
    let r = edits.crop;
    s.chosen = Some(Rect::new(
        r.x as i32,
        r.y as i32,
        (r.x + r.w) as i32,
        (r.y + r.h) as i32,
    ));
    s
}

enum Drag {
    Crop(Selection),
    Slider(usize),
}

pub(super) struct Editor {
    history: History,
    pending: Option<Leave>,
    photo: Track,
    sliders: [Track; 3],
    drag: Option<(Edits, Drag)>,
    base: Option<Arc<Preview>>,
    rendered: Option<(Edits, Arc<RenderImage>)>,
    job: Option<Task<()>>,
}

impl Editor {
    fn can(&self, action: Action) -> bool {
        let h = &self.history;
        match action {
            Action::Save => h.changed() && h.now.within_limits() && self.drag.is_none(),
            Action::Undo => !h.undo.is_empty(),
            Action::Redo => !h.redo.is_empty(),
            Action::Reset => h.changed(),
            Action::Crop(ratio) => h.now.crop != h.now.centered(ratio),
            Action::Filter(levels) => h.now.levels != levels,
            Action::Level(i, by) => (h.now.levels[i] + by).clamp(-100, 100) != h.now.levels[i],
            _ => true,
        }
    }

    fn position(&self, p: Position) -> Point {
        let b = self.photo.get();
        let (w, h) = self.history.now.size();
        let x = (f32::from(p.x - b.origin.x) / f32::from(b.size.width) * w as f32).round();
        let y = (f32::from(p.y - b.origin.y) / f32::from(b.size.height) * h as f32).round();
        Point::new((x as i32).clamp(0, w as i32), (y as i32).clamp(0, h as i32))
    }

    fn begin_crop(&mut self, pos: Position) {
        let edits = self.history.now;
        let p = self.position(pos);
        let mut s = selection(edits);
        let tolerance =
            (8. * edits.size().0 as f32 / f32::from(self.photo.get().size.width)).round() as i32;
        let target = s.chosen.unwrap();
        // A drag inside the original frame draws a fresh crop. Once cropped, it moves the selection.
        if edits.crop == edits.centered(None) && s.hit(p, tolerance) == Hit::Move {
            s.chosen = None;
        }
        s.begin(p, target, tolerance);
        self.drag = Some((edits, Drag::Crop(s)));
    }

    fn motion(&mut self, pos: Position, finish: bool) {
        let p = self.position(pos);
        let Some((before, drag)) = &mut self.drag else {
            return;
        };
        match drag {
            Drag::Crop(s) => {
                s.motion(p);
                self.history.now.crop = s.chosen.map(region).unwrap_or(before.crop);
            }
            Drag::Slider(i) => {
                let b = self.sliders[*i].get();
                let fraction = f32::from(pos.x - b.origin.x) / f32::from(b.size.width);
                self.history.now.levels[*i] =
                    (fraction * 200. - 100.).round().clamp(-100., 100.) as i16;
            }
        }
        if finish {
            self.history.record(*before);
            self.drag = None;
        }
    }
}

impl Viewer {
    pub(in crate::ui::launcher) fn confirming_edit(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| e.pending.is_some())
    }

    pub(super) fn end_edit(&mut self, cx: &mut Context<Launcher>) {
        if let Some(e) = self.editor.take()
            && let Some((_, image)) = e.rendered
        {
            cx.drop_image(image, None);
        }
    }

    fn refresh_preview(&mut self, cx: &mut Context<Launcher>) {
        let Some(e) = &mut self.editor else { return };
        cx.notify();
        let edits = e.history.now;
        if e.job.is_some()
            || e.rendered
                .as_ref()
                .is_some_and(|(done, _)| done.same_preview(edits))
        {
            return;
        }
        let pic = self.picture.clone().unwrap();
        if edits.same_preview(Edits::new(&pic)) {
            if let Some((_, old)) = e.rendered.take() {
                cx.drop_image(old, None);
            }
            return;
        }
        let base = e.base.clone();
        e.job = Some(cx.spawn(async move |this, cx| {
            let (base, image) = cx
                .background_executor()
                .spawn(async move {
                    let base = base.unwrap_or_else(|| Arc::new(Preview::new(&pic)));
                    let image = base.render(edits);
                    (base, image)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let Some(e) = &mut app.viewer.editor else {
                    return;
                };
                e.job = None;
                e.base = Some(base);
                if e.history.now.same_preview(edits)
                    && let Some((_, old)) = e.rendered.replace((edits, image))
                {
                    cx.drop_image(old, None);
                }
                app.viewer.refresh_preview(cx);
            });
        }));
    }
}

impl Launcher {
    pub(super) fn begin_edit(&mut self, cx: &mut Context<Self>) {
        let Some(pic) = &self.viewer.picture else {
            return;
        };
        self.viewer.cache.clear(cx);
        self.viewer.drag = None;
        self.viewer.editor = Some(Editor {
            history: History::new(pic),
            pending: None,
            photo: Default::default(),
            sliders: Default::default(),
            drag: None,
            base: None,
            rendered: None,
            job: None,
        });
        cx.notify();
    }

    pub(in crate::ui::launcher) fn guard_edit(
        &mut self,
        next: Leave,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(e) = &mut self.viewer.editor else {
            return false;
        };
        if self.busy {
            return true;
        }
        if !e.history.changed() {
            return false;
        }
        if self.prompt.is_none() {
            e.pending = Some(next);
            self.prompt = Some(Prompt::Confirm);
            w.focus(&self.focus, cx);
            cx.notify();
        }
        true
    }

    pub(in crate::ui::launcher) fn resolve_edit(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(next) = self.viewer.editor.as_mut().and_then(|e| e.pending.take()) else {
            return;
        };
        if !accept {
            if matches!(next, Leave::Quit) {
                desktop::pictures::stay(self.tray.handle());
            }
            if matches!(next, Leave::Incoming) {
                self.incoming_image = None;
            }
            return;
        }
        self.viewer.end_edit(cx);
        self.viewer.notice = None;
        match next {
            Leave::View | Leave::Incoming => {}
            Leave::Quit => cx.quit(),
        }
    }

    fn save_edit(&mut self, edits: Edits, w: &Window, cx: &mut Context<Self>) {
        let Some(path) = self.viewer.path.clone() else {
            return;
        };
        let pic = self.viewer.picture.clone().unwrap();
        let owner = native::hwnd(w);
        self.busy = true;
        self.viewer.notice = Some("正在保存 PNG 副本…".into());
        cx.spawn(async move |this, cx| {
            let result = match IMAGES
                .pick(owner, Some((path, crate::viewer::edit::Format::Png)))
                .await
            {
                Ok(Some(dest)) => {
                    cx.background_executor()
                        .spawn(async move {
                            edits.save_copy(&pic, &dest)?;
                            Ok(Some(dest))
                        })
                        .await
                }
                other => other,
            };
            let _ = this.update(cx, |app, cx| {
                app.busy = false;
                app.viewer.notice = None;
                match result {
                    Ok(Some(path))
                        if path
                            .metadata()
                            .is_ok_and(|m| m.len() > crate::viewer::tiles::MAX_FILE) =>
                    {
                        app.viewer.notice = Some(
                            "副本已保存。文件大于 1 GiB，无法重新打开，已保留当前编辑。".into(),
                        );
                    }
                    Ok(Some(path)) => {
                        app.viewer.folder = None;
                        app.load_image(path, cx);
                        app.viewer.notice = Some("已打开 PNG 副本，原图已保留。".into());
                    }
                    Ok(None) => {}
                    Err(e) => app.viewer.notice = Some(format!("未保存。{e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn edit_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.viewer.editor else {
            return;
        };
        if self.busy || self.prompt.is_some() || editor.drag.is_some() || !editor.can(action) {
            return;
        }
        w.focus(&self.focus, cx);
        self.viewer.notice = None;
        match action {
            Action::Back => {
                if !self.guard_edit(Leave::View, w, cx) {
                    self.viewer.end_edit(cx);
                }
            }
            Action::Save => {
                let edits = editor.history.now;
                self.save_edit(edits, w, cx);
            }
            _ => {
                editor.history.apply(action);
                self.viewer.refresh_preview(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn edit_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = e.keystroke.modifiers;
        if m.alt || m.platform {
            return false;
        }
        let action = match e.keystroke.key.as_str() {
            "s" if m.control => Action::Save,
            "z" if m.control && !m.shift => Action::Undo,
            "z" | "y" if m.control => Action::Redo,
            _ if m.control => return false,
            "r" => Action::Rotate,
            "left" => Action::Nudge(-1, 0, m.shift),
            "right" => Action::Nudge(1, 0, m.shift),
            "up" => Action::Nudge(0, -1, m.shift),
            "down" => Action::Nudge(0, 1, m.shift),
            "escape" => Action::Back,
            "f11" => {
                if !e.is_held && !self.busy {
                    w.toggle_fullscreen();
                }
                return true;
            }
            _ => return false,
        };
        if !e.is_held || matches!(action, Action::Nudge(..)) {
            self.edit_action(action, w, cx);
        }
        true
    }

    fn edit_motion(&mut self, pos: Position, finish: bool, cx: &mut Context<Self>) {
        if self.busy || self.prompt.is_some() {
            return;
        }
        if let Some(e) = &mut self.viewer.editor
            && e.drag.is_some()
        {
            e.motion(pos, finish);
            self.viewer.refresh_preview(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_tracks_parameters_and_resets_viewer_turns() -> anyhow::Result<()> {
        let pic = Decoder::default().open(std::path::Path::new("assets/mark.svg"))?;
        let mut h = History::new(&pic);
        assert!(!h.changed());
        for _ in 0..4 {
            h.apply(Action::Rotate);
        }
        assert!(!h.changed());
        h.apply(Action::Flip(false));
        h.apply(Action::Flip(false));
        assert!(!h.changed());
        h.apply(Action::Crop(Some((16, 9))));
        let crop = h.now.crop;
        h.apply(Action::Nudge(0, 1, false));
        assert_eq!(h.now.crop.y, crop.y + 1);
        h.apply(Action::Undo);
        assert_eq!(h.now.crop, crop);
        h.apply(Action::Redo);
        assert_eq!(h.now.crop.y, crop.y + 1);
        h.apply(Action::Undo);
        h.apply(Action::Filter([0, 0, -100]));
        assert!(h.redo.is_empty());
        for _ in 0..60 {
            h.apply(Action::Rotate);
        }
        assert_eq!(h.undo.len(), 50);
        h.apply(Action::Reset);
        assert!(!h.changed());
        let mut rotated = History::new(&pic.clockwise());
        assert!(rotated.changed());
        rotated.apply(Action::Reset);
        assert!(!rotated.changed());
        rotated.apply(Action::Undo);
        assert!(rotated.changed());
        Ok(())
    }
}
