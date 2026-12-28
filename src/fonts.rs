//! Resolve one installed family for DirectWrite/GPUI and the GDI text mask.
use std::{ptr::null_mut, sync::OnceLock};
use windows_sys::Win32::Graphics::Gdi::*;

pub const FAMILIES: [&str; 6] = [
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "Noto Sans CJK SC",
    "DengXian",
    "SimSun",
    "Segoe UI",
];

/// Extra advance after a whole grapheme. Keep the native spacing of joining
/// scripts and zero-width controls, and give full-width text a little more air.
pub fn letter_spacing(cluster: &str, size: f32) -> f32 {
    let units = match cluster.chars().next() {
        Some(
            '\u{2e80}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7af}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff01}'..='\u{ff60}'
            | '\u{20000}'..='\u{323af}',
        ) => 1.5,
        Some(' '..='~' | '\u{c0}'..='\u{2af}' | '\u{370}'..='\u{52f}') => 1.,
        _ => 0.,
    };
    units * (size / 15.)
}

unsafe extern "system" fn found(
    _: *const LOGFONTW,
    _: *const TEXTMETRICW,
    _: u32,
    data: isize,
) -> i32 {
    unsafe {
        *(data as *mut bool) = true;
    }
    0
}
pub fn primary() -> &'static str {
    static FONT: OnceLock<&'static str> = OnceLock::new();
    FONT.get_or_init(|| unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return FAMILIES[0];
        }
        let face = FAMILIES.into_iter().find(|name| {
            let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
            let mut hit = false;
            EnumFontFamiliesW(dc, wide.as_ptr(), Some(found), (&raw mut hit) as isize);
            hit
        });
        DeleteDC(dc);
        face.unwrap_or(FAMILIES[0])
    })
}
#[cfg(test)]
#[test]
fn annotation_spacing_matches_the_caret_and_selection() {
    use crate::annotation::Layout;
    let text = "中文A1";
    let plain = Layout::plain(Default::default(), text, 30).unwrap();
    let spaced = Layout::new(Default::default(), text, 30).unwrap();
    for (i, extra) in [(0, 0), (3, 3), (6, 6), (7, 8), (8, 10)] {
        let pos = spaced.caret(i);
        assert_eq!(pos.x - plain.caret(i).x, extra);
        assert_eq!(spaced.index(pos), i);
    }
    let selection = spaced.highlights(3..7);
    assert_eq!(selection[0].x, spaced.caret(3).x);
    assert_eq!(selection[0].right, spaced.caret(7).x);
}

#[cfg(test)]
#[test]
fn chinese_family_and_baselines() {
    println!("Primary family {}", primary());
    for scale in [1., 1.25, 1.5, 2.] {
        let layout = crate::annotation::Layout::new(
            Default::default(),
            "中文 A0\n下一行",
            (17. * scale) as i32,
        )
        .unwrap();
        let next = layout.caret("中文 A0\n".len());
        assert_eq!(next.y, layout.height);
        assert!(layout.bounds.width() > layout.height);
        assert_eq!(layout.index(next), "中文 A0\n".len());
    }
}
