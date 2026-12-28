//! Entirely synthetic travel card used by the UI smoke test. All sizes are physical pixels.
use crate::{
    annotation::sample_text,
    frame::{Bitmap, Scene, Snapshot, Surface},
    geometry::{Point, Rect},
};
use anyhow::Result;
use tiny_skia::{FillRule, Paint, PathBuilder, PixmapMut, Transform};

pub const DESKTOP: Rect = Rect::new(50, 50, 1050, 730);
pub const CARD: Rect = Rect::new(150, 142, 950, 602);
pub const WIDTH: u32 = 800;
pub const HEIGHT: u32 = 460;

struct Art<'a>(PixmapMut<'a>);
fn paint(color: u32) -> Paint<'static> {
    let [b, g, r, _] = color.to_le_bytes();
    let mut ink = Paint::default();
    ink.set_color_rgba8(b, g, r, 255);
    ink
}
impl Art<'_> {
    fn rectangle(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        let r = tiny_skia::Rect::from_xywh(x as f32, y as f32, w as f32, h as f32).unwrap();
        self.0.fill_rect(r, &paint(c), Transform::identity(), None);
    }
    fn poly(&mut self, points: &[(i32, i32)], col: u32) {
        let mut path = PathBuilder::new();
        path.move_to(points[0].0 as f32, points[0].1 as f32);
        for &(x, y) in &points[1..] {
            path.line_to(x as f32, y as f32);
        }
        path.close();
        self.0.fill_path(
            &path.finish().unwrap(),
            &paint(col),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    fn disk(&mut self, x: i32, y: i32, r: i32, col: u32) {
        self.0.fill_path(
            &PathBuilder::from_circle(x as f32, y as f32, r as f32).unwrap(),
            &paint(col),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}
fn coast(a: &mut Art) {
    a.rectangle(0, 0, 800, 460, 0xfffcf2);
    a.rectangle(340, 0, 460, 460, 0xc6e4df);
    a.disk(716, 86, 59, 0xffcc79);
    a.poly(
        &[
            (340, 203),
            (408, 174),
            (497, 202),
            (560, 174),
            (650, 226),
            (800, 186),
            (800, 280),
            (340, 280),
        ],
        0x9fc5bf,
    );
    a.poly(
        &[
            (340, 190),
            (410, 194),
            (471, 222),
            (525, 231),
            (575, 251),
            (340, 251),
        ],
        0x669f9d,
    );
    a.rectangle(340, 248, 460, 212, 0x398e92);
    for (x, y, w) in [
        (369, 259, 77),
        (422, 278, 80),
        (360, 291, 45),
        (523, 270, 30),
        (477, 309, 80),
        (414, 316, 44),
        (380, 347, 39),
        (453, 345, 18),
        (573, 283, 36),
    ] {
        a.rectangle(x, y, w, 2, 0xb6dfcd);
    }
    a.poly(
        &[
            (800, 180),
            (753, 195),
            (720, 224),
            (640, 234),
            (590, 268),
            (559, 271),
            (542, 296),
            (800, 300),
        ],
        0x377574,
    );
    a.poly(
        &[(800, 203), (741, 227), (619, 235), (635, 299), (800, 359)],
        0x1c5059,
    );
    a.poly(
        &[
            (800, 207),
            (714, 206),
            (648, 216),
            (619, 235),
            (750, 232),
            (800, 222),
        ],
        0x91b885,
    );
    a.poly(
        &[
            (340, 393),
            (396, 366),
            (455, 371),
            (554, 320),
            (580, 324),
            (627, 297),
            (745, 282),
            (800, 249),
            (800, 460),
            (340, 460),
        ],
        0x1e555a,
    );
    a.poly(
        &[
            (340, 431),
            (431, 410),
            (460, 419),
            (599, 355),
            (684, 365),
            (735, 348),
            (800, 347),
            (800, 460),
            (340, 460),
        ],
        0x133947,
    );
    // Beacon, lantern, gallery and two bands.
    a.poly(&[(656, 152), (684, 152), (695, 218), (644, 218)], 0xfff7db);
    a.poly(&[(652, 174), (688, 174), (691, 190), (649, 190)], 0xd95b34);
    a.rectangle(655, 130, 30, 22, 0x233d41);
    a.rectangle(660, 134, 20, 15, 0xffcd74);
    a.rectangle(668, 133, 3, 16, 0x233d41);
    a.rectangle(648, 149, 44, 5, 0x173f42);
    a.poly(&[(650, 131), (670, 115), (690, 131)], 0xd95b34);
    a.rectangle(669, 109, 2, 9, 0x244b4b);
    a.rectangle(664, 201, 10, 17, 0x173f42);
    for (x, y) in [(581, 65), (608, 52), (629, 72)] {
        a.poly(
            &[(x - 10, y - 3), (x, y), (x + 9, y - 5), (x, y + 3)],
            0x286268,
        );
    }
    for (x, y, s) in [
        (765, 274, 77),
        (737, 307, 62),
        (702, 303, 49),
        (778, 363, 70),
        (371, 429, 68),
        (404, 416, 45),
    ] {
        a.rectangle(x - 2, y - s, 4, s, 0x153a40);
        for i in 0..3 {
            let h = y - s + 16 * i;
            let w = 11 + i * 5;
            a.poly(&[(x - w, h + 30), (x, h - 6), (x + w, h + 30)], 0x153a40);
        }
    }
    a.rectangle(43, 43, 6, 22, 0x0a766a);
    a.rectangle(43, 197, 244, 1, 0xd8dfce);
    a.rectangle(43, 300, 244, 1, 0xd8dfce);
}
pub fn scene() -> Result<Snapshot> {
    let mut card = Bitmap {
        width: WIDTH,
        height: HEIGHT,
        bytes: vec![255; WIDTH as usize * HEIGHT as usize * 4],
    };
    coast(&mut Art(PixmapMut::from_bytes(
        &mut card.bytes,
        WIDTH,
        HEIGHT,
    )
    .unwrap()));
    let bounds = Rect::new(0, 0, 800, 460);
    for (x, y, s, c, body) in [
        (61, 43, 15, 0x10766c, "行程手帐    /    01"),
        (39, 94, 39, 0x173841, "海 岸 漫 游"),
        (43, 155, 15, 0x607a74, "C O A S T A L   W A L K"),
        (43, 219, 14, 0x667974, "出发时间"),
        (43, 242, 21, 0x173841, "周六   09:00"),
        (43, 321, 14, 0x667974, "同行口令"),
        (43, 345, 24, 0x173841, "ISLE   7429"),
        (43, 410, 13, 0x697f76, "全程  5.2 km    ·    预计  2 h"),
        (599, 392, 16, 0xdaf1df, "N O R T H    C A P E"),
    ] {
        sample_text(&mut card, bounds, Point::new(x, y), body, s, c)?;
    }
    let mut bitmap = Bitmap {
        width: 1000,
        height: 680,
        bytes: [191, 211, 218, 255].repeat(1000 * 680),
    };
    for (y, row) in card.bytes.as_chunks::<{ 800 * 4 }>().0.iter().enumerate() {
        let offset = ((y + 92) * 1000 + 100) * 4;
        bitmap.bytes[offset..offset + row.len()].copy_from_slice(row);
    }
    let scene = Scene::new(
        DESKTOP,
        vec![DESKTOP],
        vec![Surface {
            rect: CARD,
            opaque: true,
            ..Default::default()
        }],
    );
    Ok(Snapshot {
        scene,
        bitmap,
        composed: vec![],
    })
}
/// A long, sparse text page with repeated separators and large blank areas.
pub fn itinerary() -> Result<Bitmap> {
    let mut image = Bitmap {
        width: 360,
        height: 600,
        bytes: vec![255; 360 * 600 * 4],
    };
    let mut a = Art(PixmapMut::from_bytes(&mut image.bytes, 360, 600).unwrap());
    a.rectangle(0, 0, 360, 600, 0xfffcf2);
    a.rectangle(0, 0, 360, 108, 0x14534f);
    a.disk(306, 43, 27, 0xffcc79);
    a.poly(
        &[(204, 108), (265, 71), (308, 88), (360, 40), (360, 108)],
        0x579994,
    );
    a.poly(&[(262, 108), (328, 80), (360, 86), (360, 108)], 0x2c7774);
    let rows = [
        ("09:00", "沿海栈道", "从海湾入口出发，向北步行"),
        ("09:30", "风车岬", "在木栈桥尽头看海鸟"),
        ("10:00", "白色灯塔", "沿石阶登上观景台"),
        ("10:30", "松林小径", "穿过松林，在长椅旁休息"),
        ("11:00", "北岸码头", "抵达小渔港，行程结束"),
    ];
    for i in 0..5 {
        let y = 135 + i * 91;
        a.rectangle(80, y, 2, if i == 4 { 26 } else { 91 }, 0xc5dfcf);
        a.disk(81, y + 8, 6, 0x2a8b7c);
        a.rectangle(105, y + 62, 215, 1, 0xd8dfce);
    }
    let r = Rect::new(0, 0, 360, 600);
    for (i, (time, title, note)) in rows.into_iter().enumerate() {
        let y = 135 + i as i32 * 91;
        sample_text(&mut image, r, Point::new(17, y), time, 14, 0x227069)?;
        sample_text(&mut image, r, Point::new(105, y - 4), title, 19, 0x173841)?;
        sample_text(&mut image, r, Point::new(105, y + 27), note, 14, 0x607a74)?;
    }
    sample_text(&mut image, r, Point::new(23, 21), "海岸漫游", 28, 0xfffcf2)?;
    sample_text(
        &mut image,
        r,
        Point::new(25, 66),
        "步行路线   /   全程  5.2 km",
        14,
        0xc5e4d6,
    )?;
    Ok(image)
}
pub fn viewport(w: u32, h: u32, start: u32) -> Result<Bitmap> {
    let doc = itinerary()?;
    let desk = Rect::new(0, 0, 360, 600);
    doc.crop(
        &Scene::new(desk, vec![desk], vec![]),
        Rect::new(0, start as i32, w as i32, (start + h) as i32),
    )
}

#[test]
fn stitch_sparse_document() {
    let mut s = crate::scroll::Stitch::new(viewport(360, 200, 0).unwrap()).unwrap();
    for y in (80..=400).step_by(80) {
        assert_eq!(
            s.push(&viewport(360, 200, y).unwrap()),
            crate::scroll::Step::Appended(80)
        );
    }
    assert!(s.image.bytes == itinerary().unwrap().bytes);
}

#[test]
fn stitch_sparse_wheel_animation_and_large_steps() {
    use crate::scroll::{Step, Stitch};
    let doc = itinerary().unwrap();
    let desk = Rect::new(0, 0, 360, 600);
    let scene = Scene::new(desk, vec![desk], vec![]);
    let view = |y| doc.crop(&scene, Rect::new(0, y, 360, y + 200)).unwrap();
    for positions in [
        &[3, 16, 48, 84, 99, 100, 197, 198, 199, 200, 318, 399, 400][..],
        &[120, 210, 335, 400],
    ] {
        let mut s = Stitch::new(view(0)).unwrap();
        let mut last = 0;
        for &y in positions {
            assert_eq!(
                s.push(&view(y)),
                Step::Appended((y - last) as u32),
                "viewport {last} -> {y}"
            );
            last = y;
        }
        assert!(s.image.bytes == doc.bytes);
    }
}
