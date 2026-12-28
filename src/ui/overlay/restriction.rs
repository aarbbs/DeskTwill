//! Labels belong to the frozen preview, never the exported pixels.
use super::*;
use gpui::SharedString;
use std::io::{BufRead, BufReader, Read};

fn first_line(input: impl Read) -> Option<String> {
    let mut line = String::new();
    BufReader::new(input.take(1024)).read_line(&mut line).ok()?;
    let text = line.trim_start_matches('\u{feff}').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn custom_note(exe: &std::path::Path) -> Option<String> {
    first_line(std::fs::File::open(exe.with_file_name("DeskTwill-mask.txt")).ok()?)
}

pub(super) fn note(scene: &Scene) -> SharedString {
    if scene.blocked(scene.desktop)
        && let Ok(exe) = std::env::current_exe()
        && let Some(text) = custom_note(&exe)
    {
        return text.into();
    }
    "已开启防截屏".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Badge {
    Stripes,
    Shield,
    Short,
    Detail,
}

fn placement(pieces: &[Rect], scale: f32) -> Option<(Badge, Rect)> {
    // One badge per window. Prefer a readable fragment over a long, narrow sliver.
    pieces
        .iter()
        .map(|&r| {
            let (w, h) = (r.width() as f32 / scale, r.height() as f32 / scale);
            let style = if w >= 144. && h >= 74. {
                Badge::Detail
            } else if w >= 104. && h >= 40. {
                Badge::Short
            } else if w >= 28. && h >= 28. {
                Badge::Shield
            } else {
                Badge::Stripes
            };
            (style, r)
        })
        .max_by_key(|(style, r)| (*style, r.width() * r.height()))
}

pub(super) fn hover_note(scene: &Scene, p: Point, scale: f32, note: &str) -> Option<String> {
    let mask = scene
        .protected
        .iter()
        .find(|w| w.visible.iter().any(|r| r.contains(p)))?;
    let (style, r) = placement(&mask.visible, scale)?;
    (style != Badge::Detail || !r.contains(p))
        .then(|| format!("{} · {note}", mask.app.as_deref().unwrap_or("此应用")))
}

pub(super) fn badges<'a>(
    scene: &'a Scene,
    m: Mapping,
    note: &'a SharedString,
    p: &'static Palette,
) -> impl Iterator<Item = Div> + 'a {
    scene.protected.iter().filter_map(move |mask| {
        let (style, r) = placement(&mask.visible, m.scale)?;
        if style == Badge::Stripes {
            return None;
        }
        let w = r.width() as f32 / m.scale;
        let h = r.height() as f32 / m.scale;
        let tint = p.warning;
        let base = div()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(p.panel))
            .rounded(px(11.))
            .border_1()
            .border_color(rgb(p.line))
            .text_color(rgb(p.text));
        let badge = match style {
            Badge::Detail => {
                let width = (w - 62.).min(250.);
                let title = mask.app.as_deref().unwrap_or("此应用");
                base.h(px(60.))
                    .px(px(11.))
                    .gap(px(8.))
                    .child(icon(Icon::Shield, 20., tint))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .max_w(px(width))
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(15.))
                                    .line_height(px(22.))
                                    .child(title.to_owned()),
                            )
                            .child(
                                div()
                                    .max_w(px(width))
                                    .truncate()
                                    .text_color(rgb(p.muted))
                                    .text_size(px(13.))
                                    .line_height(px(19.))
                                    .child(note.clone()),
                            ),
                    )
            }
            Badge::Short => base
                .h(px(30.))
                .px(px(9.))
                .gap(px(5.))
                .text_size(px(13.))
                .child(icon(Icon::Shield, 16., tint))
                .child("截图受限"),
            Badge::Shield => base.size(px(24.)).child(icon(Icon::Shield, 16., tint)),
            Badge::Stripes => unreachable!(),
        };
        // Clip to this exact visible piece and leave pointer handling to the selection.
        Some(
            at(m.x(r.x), m.y(r.y), w, h)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(badge),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reads_the_application_mask() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("DeskTwill.exe");
        assert_eq!(custom_note(&exe), None);
        let path = dir.path().join("DeskTwill-mask.txt");
        std::fs::write(&path, "新提示").unwrap();
        assert_eq!(custom_note(&exe).as_deref(), Some("新提示"));
        std::fs::write(path, "").unwrap();
        assert_eq!(custom_note(&exe), None);
    }

    #[test]
    fn customize_only_the_first_line_and_fall_back_on_bad_input() {
        assert_eq!(
            first_line("\u{feff}  此处已隐藏 \r\n第二行".as_bytes()).as_deref(),
            Some("此处已隐藏")
        );
        assert_eq!(first_line(&b"  \n"[..]), None);
        assert_eq!(first_line(&[0xff][..]), None);
    }

    #[test]
    fn sliver_uses_hover_notice_and_keeps_it_off_the_foreground() {
        use crate::frame::Surface;
        let screen = Rect::new(-200, -100, 100, 100);
        let front = Rect::new(-190, -100, 100, 100);
        let mut scene = Scene::new(
            screen,
            vec![screen],
            vec![
                Surface {
                    rect: front,
                    opaque: true,
                    ..Default::default()
                },
                Surface {
                    rect: screen,
                    exclusion: Some(1),
                    ..Default::default()
                },
            ],
        );
        let p = Point::new(-191, 0);
        let text = "已开启防截屏";
        assert_eq!(
            hover_note(&scene, p, 1., text).as_deref(),
            Some("此应用 · 已开启防截屏")
        );
        scene.protected[0].app = Some("远山".into());
        assert_eq!(
            hover_note(&scene, p, 1., "已隐藏").as_deref(),
            Some("远山 · 已隐藏")
        );
        assert_eq!(hover_note(&scene, Point::new(-190, 0), 1., text), None);
    }

    #[test]
    fn visible_fragments_scale_and_collapse_without_leaving_the_mask() {
        let r = Rect::new(-300, 0, 0, 160);
        let strip = Rect::new(-3840, -20, 0, 0);
        assert_eq!(placement(&[], 1.), None);
        assert_eq!(placement(&[strip, r], 2.), Some((Badge::Detail, r)));
        assert_eq!(placement(&[r], 2.5), Some((Badge::Short, r)));
        assert_eq!(placement(&[r], 3.), Some((Badge::Shield, r)));
        assert_eq!(placement(&[strip], 1.), Some((Badge::Stripes, strip)));
    }
}
