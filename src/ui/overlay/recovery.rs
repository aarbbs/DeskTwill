//! A second capture updates the selection and waits for an explicit copy or save.
use super::*;

impl Overlay {
    fn composed_at(&self, r: Rect) -> bool {
        self.snap
            .composed
            .iter()
            .any(|part| part.intersection(r).is_some())
    }

    pub(super) fn diagnosis(&self, r: Rect) -> &'static str {
        let s = &self.snap.scene;
        if s.covered(r) {
            "P2 · 选区全部受限"
        } else if s.blocked(r) {
            "P1 · 受限部分已遮挡"
        } else if self.attempted == Some(r) {
            "C1 · 合成截图不可用，已保留原图"
        } else if self.composed_at(r) {
            "C0 · 已使用系统合成画面，请核对选区"
        } else if s.unverified_at(r) {
            "U1 · 部分窗口状态未知，请核对选区"
        } else {
            "G0 · 常规截图，未检测到限制"
        }
    }

    pub(super) fn refresh_selection(&mut self, r: Rect, w: &mut Window, cx: &mut Context<Self>) {
        let s = &self.snap.scene;
        if self.busy
            || self.closing
            || self.mode != Mode::Shot
            || s.blocked(r)
            || self.selection.dragging()
            || self.editor.dragging()
            || self.editor.writing().is_some()
        {
            return;
        }
        let owner = native::hwnd(w);
        self.crop.cancel();
        let desktop = s.desktop;
        self.selection.chosen = Some(r);
        self.error = None;
        self.attempted = Some(r);
        self.busy = true;
        let recover = self.services.recover;
        let scene = s.clone();
        cx.spawn_in(w, async move |view, cx| {
            // A monitor frame must not include DeskTwill itself.
            native::remove_escape(owner);
            let result = async {
                let _hidden = native::Hidden::hide(owner)?;
                cx.background_executor()
                    .spawn(async move { recover(&scene, r) })
                    .await
            }
            .await;
            let _ = view.update_in(cx, |this, w, cx| {
                this.busy = false;
                if this.closing {
                    return;
                }
                let shown = native::show_overlay(owner, desktop);
                let snap = Arc::make_mut(&mut this.snap);
                let changed = shown
                    .and(result)
                    .and_then(|pixels| snap.bitmap.blit(desktop, &pixels, r, r));
                if changed.is_ok() {
                    this.attempted = None;
                    snap.composed.retain(|a| a.intersection(r) != Some(*a));
                    snap.composed.push(r);
                    let image = render_bitmap(snap.bitmap.clone());
                    let _ = w.drop_image(std::mem::replace(&mut this.image, image));
                    this.rendered = None;
                    if let Some(p) = this.preview.take() {
                        let _ = w.drop_image(p.image);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn adjust(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(area) = self.selection.chosen else {
            return;
        };
        if self.busy
            || self.closing
            || self.editor.composing()
            || self.editor.dragging()
            || self.selection.dragging()
            || self.mode != Mode::Shot
        {
            return;
        }
        self.editor.finish();
        self.editor.tool = Tool::Select;
        // Retain coordinates and edits for one deliberate retry. No frozen pixels.
        let retry = Retry {
            area,
            monitors: self.snap.scene.monitors.clone(),
            editor: std::mem::take(&mut self.editor),
        };
        self.closing = true;
        let _ = self.done.try_send(Finish::Retry(Box::new(retry)));
        w.remove_window();
        cx.notify();
    }

    pub(super) fn guidance(
        &self,
        m: Mapping,
        r: Rect,
        bar: &Bar,
        cx: &Context<Self>,
    ) -> Option<(Div, gpui::Bounds<f32>)> {
        if self.mode != Mode::Shot || self.busy || self.editor.writing().is_some() {
            return None;
        }
        let scene = &self.snap.scene;
        let (title, detail, warning) = if scene.blocked(r) {
            (
                if scene.covered(r) {
                    "此区域无法截图"
                } else {
                    "部分区域受限，斜纹会保留在图片中"
                },
                if scene.covered(r) {
                    "请调整选区，或使用原应用的导出功能"
                } else {
                    "请核对斜纹范围，或调整选区后再导出"
                },
                true,
            )
        } else if self.attempted == Some(r) {
            ("刷新失败，仍为原图", "请核对内容，或按 F5 再次刷新", true)
        } else if self.resumed {
            (
                "已重新截图，请核对选区",
                "核对画面和标注位置后再导出",
                false,
            )
        } else if self.composed_at(r) {
            ("已使用系统合成画面", "请核对选区后再复制或保存", false)
        } else {
            return None;
        };
        let monitor = scene.monitor(self.anchor);
        let width = (monitor.width() as f32 / m.scale - 16.).min(if warning { 432. } else { 310. });
        let height = if width < 396. && warning { 95. } else { 70. };
        let x = m.x(monitor.x) + (monitor.width() as f32 / m.scale - width) / 2.;
        let top = m.y(monitor.y) + 9.;
        let bottom = m.y(monitor.bottom) - height - 10.;
        let (dock_x, dock_y, k) = self.position_dock(m);
        let (a, b) = bar.occupied(self.editor.tool != Tool::Select);
        let clear = |y: f32| {
            let overlaps = |l: f32, t: f32, right: f32, bottom: f32| {
                x < right && x + width > l && y < bottom + 5. && y + height > t - 5.
            };
            !overlaps(bar.x, a, bar.x + bar.width, b)
                && !overlaps(dock_x, dock_y, dock_x + modes::DOCK_WIDTH * k, dock_y + 46.)
                && !overlaps(
                    bar.label_x,
                    bar.label_y,
                    bar.label_x + 148.,
                    bar.label_y + 27.,
                )
        };
        let y = [
            top + 63.,
            bottom,
            top,
            b + 8.,
            a - height - 8.,
            dock_y + 54.,
            dock_y - height - 8.,
        ]
        .into_iter()
        .filter(|y| *y >= top && *y <= bottom && clear(*y))
        .min_by_key(|y| i32::from(*y < m.y(r.bottom) && *y + height > m.y(r.y)))?;
        let p = palette(cx);
        let tint = if warning { p.warning } else { p.success };
        Some((
            at(x, y, width, height)
                .flex()
                .items_center()
                .gap(px(11.))
                .px(px(15.))
                .bg(rgb(p.panel))
                .rounded(px(14.))
                .shadow_md()
                .text_color(rgb(p.text))
                .cursor_default()
                .occlude()
                .on_mouse_move(cx.listener(Self::motion))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .when(width >= 370. || !warning, |s| {
                    s.child(icon(
                        if warning { Icon::Shield } else { Icon::Check },
                        21.,
                        tint,
                    ))
                })
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(
                            div()
                                .text_size(px(13.))
                                .line_height(px(19.))
                                .text_color(rgb(p.muted))
                                .child(detail),
                        ),
                )
                .when(warning, |s| {
                    s.child(
                        div()
                            .id("adjust")
                            .flex()
                            .items_center()
                            .justify_center()
                            .h(px(34.))
                            .px(px(11.))
                            .button(p.primary)
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .rounded(px(9.))
                            .on_click(cx.listener(|this, _, w, cx| this.adjust(w, cx)))
                            .child("返回调整"),
                    )
                }),
            gpui::Bounds::new(gpui::point(x, y), gpui::size(width, height)),
        ))
    }
}
