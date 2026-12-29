//! The main window has its own preference, independent of tool settings.
use super::{MIN_HEIGHT, MIN_WIDTH};
use crate::store::Store;
use gpui::{App, Bounds, DisplayId, Pixels, Window, WindowBounds, point, px, size};
use serde::{Deserialize, Serialize};

const KEY: &str = "launcher.placement";

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Placement {
    display: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    maximized: bool,
}

impl Placement {
    pub fn load(db: &Store) -> Option<Self> {
        let raw = db.option(KEY).ok()??;
        let saved: Self = serde_json::from_str(&raw).ok()?;
        (saved.width > 0. && saved.height > 0. && !saved.display.is_empty()).then_some(saved)
    }

    pub fn save(&self, db: &Store) -> anyhow::Result<()> {
        db.put(KEY, &serde_json::to_string(self)?)
    }

    pub fn capture(w: &Window, maximized: bool, cx: &App) -> Option<Self> {
        let display = w.display(cx)?;
        // GPUI reads Win32's normal placement even while maximized. On Windows
        // this is in workspace coordinates, already excluding a top/left taskbar.
        let normal = w.window_bounds().get_bounds();
        let offset = normal.origin - display.bounds().origin;
        (normal.size.width > px(0.) && normal.size.height > px(0.)).then_some(Self {
            display: display.uuid().ok()?.to_string(),
            x: offset.x.into(),
            y: offset.y.into(),
            width: normal.size.width.into(),
            height: normal.size.height.into(),
            maximized,
        })
    }

    pub fn restore(&self, cx: &App) -> Option<(DisplayId, WindowBounds)> {
        let original = cx
            .displays()
            .into_iter()
            .find(|d| d.uuid().is_ok_and(|id| id.to_string() == self.display));
        let center = original.is_none();
        let display = original.or_else(|| cx.primary_display())?;
        let workspace = Bounds::new(display.bounds().origin, display.visible_bounds().size);
        Some((display.id(), self.fit(workspace, center)))
    }

    fn fit(&self, work: Bounds<Pixels>, center: bool) -> WindowBounds {
        // Preserve logical sizes across DPI changes. Only move a saved window
        // when its previous monitor disappeared or its edges no longer fit.
        let axis = |offset: f32, length: f32, available: Pixels, minimum: f32| {
            let available = f32::from(available).max(1.);
            let oversized = length.max(minimum) > available;
            let length = if oversized {
                (available - 32.).max(1.)
            } else {
                length.max(minimum)
            };
            let remaining = available - length;
            let offset = if center || oversized {
                remaining / 2.
            } else {
                offset.clamp(0., remaining)
            };
            (px(offset), px(length))
        };
        let (x, width) = axis(self.x, self.width, work.size.width, MIN_WIDTH);
        let (y, height) = axis(self.y, self.height, work.size.height, MIN_HEIGHT);
        let bounds = Bounds::new(work.origin + point(x, y), size(width, height));
        if self.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> Placement {
        Placement {
            display: "second".into(),
            x: 128.,
            y: 72.,
            width: 1032.,
            height: 624.,
            maximized: false,
        }
    }

    #[test]
    fn restored_window_follows_the_monitor_and_keeps_logical_dimensions() {
        // A secondary display to the left, with its top above the primary.
        let work = Bounds::new(point(px(-1536.), px(-240.)), size(px(1536.), px(824.)));
        let normal = saved().fit(work, false);
        assert!(matches!(normal, WindowBounds::Windowed(_)));
        let bounds = normal.get_bounds();
        assert_eq!(bounds.origin, point(px(-1408.), px(-168.)));
        assert_eq!(bounds.size, size(px(1032.), px(624.)));
        let mut saved = saved();
        saved.maximized = true;
        assert!(matches!(saved.fit(work, false), WindowBounds::Maximized(b) if b == bounds));
        for scale in [1., 1.25, 1.5, 1.75, 2., 2.5] {
            let physical = bounds.to_device_pixels(scale);
            assert_eq!(physical.size.to_pixels(scale), bounds.size);
        }
    }

    #[test]
    fn unplugged_monitor_recenters_and_smaller_work_area_keeps_title_bar_visible() {
        let work = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(720.)));
        let mut saved = saved();
        let centered = saved.fit(work, true).get_bounds();
        assert_eq!(centered.center(), work.center());
        assert_eq!(centered.size, size(px(1032.), px(624.)));
        saved.x = 2000.;
        saved.y = -300.;
        assert_eq!(
            saved.fit(work, false).get_bounds().origin,
            point(px(248.), px(0.))
        );
        let small = Bounds::new(work.origin, size(px(640.), px(360.)));
        let fitted = saved.fit(small, false).get_bounds();
        assert_eq!(fitted.origin, point(px(16.), px(16.)));
        assert_eq!(fitted.size, size(px(608.), px(328.)));
    }

    #[test]
    fn window_state_survives_reopen_and_invalid_data_does_not_reset_preferences()
    -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        assert!(Placement::load(&db).is_none());
        let mut p = saved();
        p.maximized = true;
        p.save(&db)?;
        drop(db);
        let db = Store::open(dir.path())?;
        assert_eq!(Placement::load(&db), Some(p));
        db.put("desktop.v1", r#"{"onboarded":true}"#)?;
        db.put(KEY, "{")?;
        assert!(Placement::load(&db).is_none());
        assert!(super::super::options::Options::load(&db)?.onboarded);
        Ok(())
    }
}
