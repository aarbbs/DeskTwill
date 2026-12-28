use super::*;
use crate::{
    frame::{Bitmap, Scene, Snapshot},
    output,
    scroll::fixture,
};

const DESK: Rect = Rect::new(-200, -100, 200, 200);
const REGION: Rect = Rect::new(-180, -90, 160, 175);
fn snap() -> Snapshot {
    Snapshot {
        composed: vec![],
        scene: Scene::new(DESK, vec![DESK], vec![]),
        bitmap: fixture(400, 300, 0),
    }
}
fn gesture(e: &mut Editor, tool: Tool, a: (i32, i32), b: (i32, i32)) {
    e.tool = tool;
    e.begin(Point::new(a.0, a.1), 1.5);
    if tool == Tool::Pen {
        e.extend(Point::new(-40, 100));
    }
    if tool == Tool::Text {
        e.text_mut()
            .unwrap()
            .replace(None, "清风\n灯塔", false, None);
    }
    e.extend(Point::new(b.0, b.1));
    e.finish();
}
#[test]
fn one_gesture_one_entry_and_branch() {
    let mut e = Editor::default();
    gesture(&mut e, Tool::Pen, (-10, 20), (45, 17));
    gesture(&mut e, Tool::Text, (5, 20), (55, 20));
    assert_eq!(e.done.len(), 2);
    assert_eq!(e.done[1].style.font, 33);
    assert_eq!(e.done[0].style.width, 6);
    e.history(false);
    assert_eq!(e.done.len(), 1);
    e.history(true);
    assert_eq!(e.done.len(), 2);
    e.history(false);
    e.tool = Tool::Arrow;
    e.begin(Point::default(), 1.);
    e.extend(Point::new(90, 80));
    assert!(e.cancel_draft());
    assert!(e.can_history(true));
    gesture(&mut e, Tool::Rectangle, (0, 0), (5, 3));
    assert!(!e.can_history(true));
    assert_eq!(e.done.len(), 2);
}

#[test]
fn five_marks_preview_png_and_dib_agree() {
    let source = snap();
    let mut editor = Editor::default();
    let raw = source.bitmap.crop(&source.scene, REGION).unwrap();
    let mut image = compose(&source, &editor, REGION).unwrap();
    assert!(image.bytes == raw.bytes);
    for (tool, a, b) in [
        (Tool::Rectangle, (-40, -15), (-129, -50)),
        (Tool::Arrow, (-70, 40), (60, 40)),
        (Tool::Pen, (-130, 80), (80, 100)),
        (Tool::Text, (20, -50), (0, 0)),
        (Tool::Mosaic, (118, 110), (36, 58)),
    ] {
        gesture(&mut editor, tool, a, b);
        let next = compose(&source, &editor, REGION).unwrap();
        assert!(next.bytes != image.bytes, "{tool:?} must change pixels");
        image = next;
    }
    let r = preview_bounds(&editor, REGION).unwrap().unwrap();
    let preview = patch(&source, &editor, r).unwrap();
    assert_eq!((image.width, image.height), (340, 265));
    for (i, p) in image.bytes.as_chunks::<4>().0.iter().enumerate() {
        let x = REGION.x + (i % 340) as i32;
        let y = REGION.y + (i / 340) as i32;
        let want = if r.contains(Point::new(x, y)) {
            let j = ((y - r.y) * r.width() + x - r.x) as usize * 4;
            &preview.bytes[j..j + 4]
        } else {
            &raw.bytes[i * 4..i * 4 + 4]
        };
        assert_eq!(p, want);
    }
    let dib = output::dib(&image);
    assert_eq!(dib.len(), image.bytes.len() + 40);
    assert!(
        dib[40..].rchunks_exact(340 * 4).eq(image
            .bytes
            .as_chunks::<{ 340 * 4 }>()
            .0
            .iter()
            .map(|p| p.as_slice()))
    );
    let dir = tempfile::tempdir_in(std::env::current_exe().unwrap().parent().unwrap()).unwrap();
    let file = dir.path().join("标注.png");
    output::save_png(&file, image.clone()).unwrap();
    let read = image::open(file).unwrap().into_rgba8();
    assert_eq!(read.dimensions(), (340, 265));
    for ([b, g, r, a], rgba) in image
        .bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .zip(read.pixels())
    {
        assert_eq!(rgba.0, [r, g, b, 255]);
        assert_eq!(a, 255);
    }
    assert!(source.bitmap.bytes == fixture(400, 300, 0).bytes);
}

#[test]
fn mosaic_outline_tracks_only_the_active_drag() {
    let source = snap();
    let mut e = Editor {
        tool: Tool::Mosaic,
        ..Default::default()
    };
    e.begin(Point::new(30, 40), 1.5);
    assert_eq!(e.mosaic_draft(REGION), None);
    e.extend(Point::new(-50, -10));
    assert_eq!(e.mosaic_draft(REGION), Some(Rect::new(-50, -10, 30, 40)));
    e.extend(Point::new(-200, -100));
    assert_eq!(e.mosaic_draft(REGION), Some(Rect::new(-180, -90, 30, 40)));
    let draft = compose(&source, &e, REGION).unwrap();
    e.finish();
    assert_eq!(e.mosaic_draft(REGION), None);
    assert_eq!(compose(&source, &e, REGION).unwrap().bytes, draft.bytes);

    e.begin(Point::new(0, 0), 1.);
    e.extend(Point::new(1, 1));
    assert_eq!(e.mosaic_draft(REGION), Some(Rect::new(0, 0, 1, 1)));
    e.cancel_draft();
    assert_eq!(e.mosaic_draft(REGION), None);
    e.tool = Tool::Rectangle;
    e.begin(Point::new(0, 0), 1.);
    e.extend(Point::new(50, 50));
    assert_eq!(e.mosaic_draft(REGION), None);
}

#[test]
fn classic_mosaic_is_flat_and_clipped_even_for_one_pixel() {
    let source = snap();
    let mut e = Editor::default();
    e.settings.mosaic = MosaicMode::Classic;
    gesture(&mut e, Tool::Mosaic, (12, 12), (-16, -16));
    let image = compose(&source, &e, Rect::new(-10, -10, 1, 1)).unwrap();
    assert!(
        image
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p == &image.bytes[..4])
    );
    let tiny = compose(&source, &e, Rect::new(-1, -1, 0, 0)).unwrap();
    assert_eq!(tiny.bytes, [112, 112, 112, 255]);
}

#[test]
fn secure_and_solid_replace_all_source_pixels_and_survive_replay() {
    let source = snap();
    let mut changed = snap();
    for pixel in changed.bitmap.bytes.as_chunks_mut::<4>().0 {
        *pixel = [0, 255, 0, 255];
    }
    let r = Rect::new(-73, -51, 64, 45);
    let raw = source.bitmap.crop(&source.scene, REGION).unwrap();
    for mode in [MosaicMode::Secure, MosaicMode::Solid] {
        let mut e = Editor::default();
        assert_eq!(e.settings.mosaic, MosaicMode::Secure);
        e.settings.mosaic = mode;
        e.settings.solid_color = 0x123456;
        gesture(&mut e, Tool::Mosaic, (r.right, r.bottom), (r.x, r.y));
        let mask = compose(&source, &e, r).unwrap();
        assert_eq!(mask.bytes, compose(&changed, &e, r).unwrap().bytes);
        for px in mask.bytes.as_chunks::<4>().0 {
            assert_eq!(px[3], 255);
            if mode == MosaicMode::Solid {
                assert_eq!(*px, [0x56, 0x34, 0x12, 255]);
            }
        }
        let mut expected = raw.clone();
        expected.blit(REGION, &mask, r, r).unwrap();
        assert_eq!(compose(&source, &e, REGION).unwrap().bytes, expected.bytes);
        for crop in [Rect::new(-23, -21, 57, 41), Rect::new(-1, -1, 0, 0)] {
            let reference = mask.crop(&Scene::new(r, vec![r], vec![]), crop).unwrap();
            assert_eq!(patch(&source, &e, crop).unwrap().bytes, reference.bytes);
        }
        e.settings.mosaic = MosaicMode::Classic;
        e.settings.solid_color = 0xffffff;
        e.history(false);
        assert_eq!(compose(&source, &e, REGION).unwrap().bytes, raw.bytes);
        e.history(true);
        assert_eq!(compose(&source, &e, REGION).unwrap().bytes, expected.bytes);
    }
}

#[test]
fn overlapping_classic_blocks_do_not_leak_later_redactions() {
    let source = snap();
    let mut changed = snap();
    let secret = Rect::new(-3, -7, 8, 2);
    let other = Bitmap {
        width: 11,
        height: 9,
        bytes: [255, 255, 255, 255].repeat(11 * 9),
    };
    changed.bitmap.blit(DESK, &other, secret, secret).unwrap();
    for mode in [MosaicMode::Secure, MosaicMode::Solid] {
        let mut e = Editor {
            tool: Tool::Pen,
            ..Default::default()
        };
        e.begin(Point::new(2, -3), 1.);
        e.finish();
        e.settings.mosaic = MosaicMode::Classic;
        gesture(&mut e, Tool::Mosaic, (-18, -18), (18, 18));
        let render = |s: &Snapshot, e: &Editor| compose(s, e, REGION).unwrap().bytes;
        assert_ne!(render(&source, &e), render(&changed, &e));
        e.settings.mosaic = mode;
        gesture(
            &mut e,
            Tool::Mosaic,
            (secret.x, secret.y),
            (secret.right, secret.bottom),
        );
        assert_eq!(render(&source, &e), render(&changed, &e));
        let masked = render(&source, &e);
        e.done[0].style.color = 0xffffff;
        assert_eq!(masked, render(&source, &e));
    }
}

#[test]
fn moving_or_resizing_recrops_anchored_annotations() {
    let source = snap();
    let mut e = Editor::default();
    gesture(&mut e, Tool::Rectangle, (-90, 0), (90, 70));
    let original = compose(&source, &e, REGION).unwrap();
    for area in [
        Rect::new(-65, -20, 115, 50),
        Rect::new(-90, 10, 6, 105),
        Rect::new(135, 10, 160, 25),
    ] {
        let after = compose(&source, &e, area).unwrap();
        let cropped = original
            .crop(&Scene::new(REGION, vec![REGION], vec![]), area)
            .unwrap();
        assert!(after.bytes == cropped.bytes);
    }
}
