//! Application chrome only. Capture, annotation and recording colors are independent.
use gpui::{
    App, Context, Div, Global, Render, Stateful, Window, WindowAppearance, div, prelude::*, px, rgb,
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preference {
    #[default]
    System,
    Light,
    Dark,
}

impl Preference {
    fn read(path: &Path) -> Self {
        match fs::read_to_string(path).unwrap_or_default().trim() {
            "dark" => Self::Dark,
            "light" => Self::Light,
            _ => Self::System,
        }
    }

    fn save(self, path: &Path) -> io::Result<()> {
        let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(match self {
            Self::System => b"system",
            Self::Dark => b"dark",
            Self::Light => b"light",
        })?;
        file.persist(path)?;
        Ok(())
    }

    fn resolve(self, system: WindowAppearance) -> &'static Palette {
        let dark = match self {
            Self::System => matches!(
                system,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
            Self::Light => false,
            Self::Dark => true,
        };
        if dark { &DARK } else { &LIGHT }
    }
}

pub struct Theme {
    pub preference: Preference,
    system: WindowAppearance,
    path: Option<PathBuf>,
}
impl Global for Theme {}

impl Theme {
    pub fn init(cx: &mut App, path: Option<PathBuf>) {
        cx.set_global(Self {
            preference: path.as_deref().map(Preference::read).unwrap_or_default(),
            system: cx.window_appearance(),
            path,
        });
    }

    pub fn select(preference: Preference, cx: &mut App) -> io::Result<()> {
        cx.global_mut::<Self>().preference = preference;
        cx.refresh_windows();
        let path = cx
            .global::<Self>()
            .path
            .as_deref()
            .ok_or(io::ErrorKind::NotFound)?;
        preference.save(path)
    }

    // GPUI receives Windows' ImmersiveColorSet broadcasts per window. A hidden
    // launcher and a newly opened popup must agree even after an OS change.
    pub fn watch(window: &Window, cx: &mut App) {
        fn sync(window: &Window, cx: &mut App) {
            let system = window.appearance();
            if cx.global::<Theme>().system != system {
                let theme = cx.global_mut::<Theme>();
                theme.system = system;
                if theme.preference == Preference::System {
                    cx.refresh_windows();
                }
            }
        }
        sync(window, cx);
        window
            .observe_window_appearance(|w, cx| sync(w, cx))
            .detach();
    }
}

pub fn palette(cx: &App) -> &'static Palette {
    let theme = cx.global::<Theme>();
    theme.preference.resolve(theme.system)
}

#[derive(Clone, Copy)]
pub struct Button {
    pub fg: u32,
    fill: Option<u32>,
    feedback: Option<(u32, u32)>,
}

impl Button {
    pub(super) fn enabled(self) -> bool {
        self.feedback.is_some()
    }
    pub fn with_fill(self, fill: u32) -> Self {
        Self {
            fill: Some(fill),
            ..self
        }
    }

    pub fn unfilled(self) -> Self {
        Self { fill: None, ..self }
    }

    /// Briefly lock a control during a write without recoloring the whole group.
    pub fn pending(self, busy: bool) -> Self {
        if busy {
            Self {
                feedback: None,
                ..self
            }
        } else {
            self
        }
    }

    const fn filled(fg: u32, fill: u32, hover: u32, pressed: u32) -> Self {
        Self {
            fg,
            fill: Some(fill),
            feedback: Some((hover, pressed)),
        }
    }
    const fn plain(fg: u32, hover: u32, pressed: u32) -> Self {
        Self {
            fg,
            fill: None,
            feedback: Some((hover, pressed)),
        }
    }
    const fn disabled(fg: u32, fill: u32) -> Self {
        Self {
            fg,
            fill: Some(fill),
            feedback: None,
        }
    }
}

pub trait ButtonStyle {
    /// Register style, focus and activation together so they cannot disagree.
    fn action_button(
        self,
        style: Button,
        index: isize,
        click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self;
    fn button(self, style: Button) -> Self;
    fn keyboard_button(self, style: Button, index: isize) -> Self;
}

impl ButtonStyle for Stateful<Div> {
    fn action_button(
        self,
        style: Button,
        index: isize,
        click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.keyboard_button(style, index)
            .when(style.enabled(), |s| s.on_click(click))
    }
    fn keyboard_button(self, style: Button, index: isize) -> Self {
        self.when(style.feedback.is_some(), |b| b.tab_index(index))
            .button(style)
    }
    fn button(self, style: Button) -> Self {
        let button = self
            .role(gpui::Role::Button)
            .text_color(rgb(style.fg))
            .when_some(style.fill, |s, fill| s.bg(rgb(fill)));
        match style.feedback {
            Some((hover, pressed)) => button
                .focus_visible(|s| s.border_2().border_color(rgb(style.fg)))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(hover)))
                .active(|s| s.bg(rgb(pressed))),
            None => button
                .tab_stop(false)
                .aria_description("当前不可用")
                .cursor_default(),
        }
    }
}

impl Palette {
    // Use with action_button. Disabled actions have no tab stop, hover or click target.
    pub fn available(&self, style: Button, enabled: bool) -> Button {
        if enabled { style } else { self.disabled }
    }
}

pub struct Palette {
    pub base: u32,
    pub rail: u32,
    pub panel: u32,
    pub stage: u32,
    pub line: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub indigo: (u32, u32),
    pub blue: (u32, u32),
    pub caret: u32,
    pub success: u32,
    pub success_bg: u32,
    pub warning: u32,
    pub warning_bg: u32,
    pub error: u32,
    pub error_bg: u32,
    pub capture: Button,
    pub primary: Button,
    pub secondary: Button,
    pub quiet: Button,
    /// Inactive option on a segment track, whose background is already tinted.
    pub segment: Button,
    pub selected: Button,
    pub danger: Button,
    pub dismiss: Button,
    pub disabled: Button,
}

pub fn bgra(color: u32) -> [u8; 4] {
    (0xff000000 | color).to_le_bytes()
}

pub(super) const LIGHT: Palette = Palette {
    base: 0xf6f8f9,
    rail: 0xffffff,
    panel: 0xffffff,
    stage: 0xe8edef,
    line: 0xdde4e7,
    text: 0x15252c,
    muted: 0x566770,
    accent: 0x096b63,
    indigo: (0x5e53ac, 0xeeeaff),
    blue: (0x235cac, 0xe3efff),
    caret: 0x08776d,
    success: 0x04745f,
    success_bg: 0xe1f6ef,
    warning: 0x8a480e,
    warning_bg: 0xffefd9,
    error: 0xb3213e,
    error_bg: 0xffe6ea,
    capture: Button::filled(0x143238, 0xe6f4f0, 0xdaf0ea, 0xcbe9e2),
    primary: Button::filled(0xffffff, 0x09665f, 0x075751, 0x084640),
    secondary: Button::filled(0x223840, 0xedf2f3, 0xe2eaed, 0xd4e0e4),
    quiet: Button::plain(0x1c343c, 0xeef4f4, 0xdceaea),
    segment: Button::plain(0x102d35, 0xc6dada, 0xa6c6c4),
    selected: Button::filled(0x075952, 0xdef3ed, 0xcbebe4, 0xb7ded6),
    danger: Button::filled(0xffffff, 0xbf2946, 0xa8203b, 0x8d1831),
    dismiss: Button::plain(0x832039, 0xffe4e9, 0xffcdd7),
    disabled: Button::disabled(0x78878d, 0xedf1f2),
};

pub(super) const DARK: Palette = Palette {
    base: 0x12191d,
    rail: 0x192227,
    panel: 0x1e292f,
    stage: 0x0e1417,
    line: 0x334249,
    text: 0xeff5f6,
    muted: 0xa9bbbf,
    accent: 0x76dfc7,
    indigo: (0xc6baff, 0x352f52),
    blue: (0xa6ceff, 0x203957),
    caret: 0x76dfc7,
    success: 0x79e1b7,
    success_bg: 0x193c36,
    warning: 0xffc181,
    warning_bg: 0x483322,
    error: 0xff96aa,
    error_bg: 0x4b2432,
    capture: Button::filled(0xe2f9f4, 0x183733, 0x214640, 0x2a524c),
    primary: Button::filled(0x082e29, 0x78dfc6, 0x97eddb, 0x5dcdb4),
    secondary: Button::filled(0xecf4f5, 0x2d3c42, 0x384950, 0x44575e),
    quiet: Button::plain(0xe2eded, 0x2b3b41, 0x33494d),
    segment: Button::plain(0xf2fafa, 0x2b4447, 0x3c565b),
    selected: Button::filled(0x90f0da, 0x15433e, 0x20534d, 0x285d57),
    danger: Button::filled(0x3b0c19, 0xff889e, 0xffa2b3, 0xf26e89),
    dismiss: Button::plain(0xff9eb1, 0x512638, 0x692b40),
    disabled: Button::disabled(0x879598, 0x263238),
};

// Reserve hover help for unlabeled actions and consequences the control cannot convey.
pub(super) trait HoverHelp {
    fn help_tip(self, text: impl Into<gpui::SharedString>) -> Self;
}

impl HoverHelp for Stateful<Div> {
    fn help_tip(self, text: impl Into<gpui::SharedString>) -> Self {
        let text = text.into();
        self.tooltip(move |_, cx| cx.new(|_| Tip(text.clone())).into())
            .tooltip_show_delay(std::time::Duration::from_millis(850))
    }
}

// Compare the final shaped text only on hover. Character counts cannot predict
// how much space a mixed CJK/Latin label needs after a resize.
pub(super) fn clipped_text(
    id: impl Into<gpui::ElementId>,
    text: impl Into<gpui::SharedString>,
) -> gpui::InteractiveText {
    let text = text.into();
    let label = gpui::StyledText::new(text.clone());
    let layout = label.layout().clone();
    gpui::InteractiveText::new(id, label).tooltip(move |_, _, cx| {
        (layout.text() != text.as_ref()).then(|| cx.new(|_| Tip(text.clone())).into())
    })
}

struct Tip(gpui::SharedString);
impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        // GPUI anchors the tooltip at the pointer and flips near the bottom.
        // Clear the hovered row on either side, except in shallow floating panels.
        let gap = ((f32::from(window.viewport_size().height) - 80.) / 4.).clamp(0., 32.);
        let bubble = div()
            .max_w(px(360.))
            .rounded(px(6.))
            .px(px(10.))
            .py(px(6.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .font(super::ui_font())
            .line_height(px(20.))
            .text_size(px(13.))
            .text_color(rgb(p.text))
            .shadow_md()
            .child(self.0.clone());
        div().py(px(gap)).child(bubble)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_changes_only_affect_automatic_mode() {
        use WindowAppearance::*;
        for (system, expected) in [
            (Light, LIGHT.base),
            (Dark, DARK.base),
            (VibrantDark, DARK.base),
            (VibrantLight, LIGHT.base),
        ] {
            assert_eq!(Preference::System.resolve(system).base, expected);
            assert_eq!(Preference::Light.resolve(system).base, LIGHT.base);
            assert_eq!(Preference::Dark.resolve(system).base, DARK.base);
        }
    }

    #[test]
    fn preferences_round_trip_and_unknown_values_follow_windows() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("DeskTwill").join("theme.txt");
        assert_eq!(Preference::read(&path), Preference::System);
        for choice in [Preference::Dark, Preference::Light, Preference::System] {
            choice.save(&path).unwrap();
            assert_eq!(Preference::read(&path), choice);
        }
        fs::write(&path, "unknown").unwrap();
        assert_eq!(Preference::read(&path), Preference::System);
    }

    fn luminance(color: u32) -> f64 {
        let linear = |byte: u8| {
            let c = f64::from(byte) / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let [b, g, r, _] = color.to_le_bytes();
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn segment_feedback_stays_distinct_on_the_track() {
        for p in [&LIGHT, &DARK] {
            let (hover, pressed) = p.segment.feedback.unwrap();
            let selected = p.primary.fill.unwrap();
            assert!(contrast(p.stage, hover) >= 1.2);
            assert!(contrast(hover, pressed) >= 1.2);
            for bg in [p.stage, hover, pressed] {
                assert!(contrast(selected, bg) >= 3.);
                assert!(contrast(p.segment.fg, bg) >= 4.5);
            }
            for button in [p.segment, p.primary, p.dismiss] {
                let pending = button.pending(true);
                assert!(!pending.enabled());
                assert_eq!((pending.fill, pending.fg), (button.fill, button.fg));
            }
        }
    }

    #[test]
    fn button_and_status_text_contrast_in_both_themes() {
        let readable = |fg, bg| {
            let ratio = contrast(fg, bg);
            assert!(ratio >= 4.5, "{fg:06x} on {bg:06x}: {ratio:.2}");
        };
        for p in [&LIGHT, &DARK] {
            for button in [
                p.capture,
                p.primary,
                p.secondary,
                p.selected,
                p.danger,
                p.quiet,
                p.dismiss,
            ] {
                let (hover, pressed) = button.feedback.unwrap();
                for bg in [button.fill.unwrap_or(p.panel), hover, pressed] {
                    readable(button.fg, bg);
                }
                assert_ne!(hover, pressed);
            }
            assert!(p.disabled.feedback.is_none());
            readable(p.muted, p.rail);
            readable(p.accent, p.rail);
            readable(p.quiet.fg, p.base);
            for fg in [p.text, p.muted, p.accent, p.caret, p.warning, p.error] {
                readable(fg, p.panel);
                readable(fg, p.base);
            }
            readable(p.success, p.success_bg);
            readable(p.indigo.0, p.indigo.1);
            readable(p.blue.0, p.blue.1);
            readable(p.warning, p.warning_bg);
            readable(p.error, p.error_bg);
        }
    }
}
