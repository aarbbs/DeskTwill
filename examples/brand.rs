//! Regenerate the Windows application and tray icon after changing assets/mark.svg.
use resvg::{tiny_skia, usvg};

fn main() -> anyhow::Result<()> {
    let tree = usvg::Tree::from_str(
        include_str!("../assets/mark.svg"),
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )?;
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut data = Vec::new();
    for n in sizes {
        let mut map = tiny_skia::Pixmap::new(n, n).unwrap();
        let scale = n as f32 / tree.size().width();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut map.as_mut(),
        );
        let png = map.encode_png()?;
        ico.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend(((6 + sizes.len() * 16 + data.len()) as u32).to_le_bytes());
        data.extend(png);
    }
    ico.extend(data);
    std::fs::write("assets/desktwill.ico", ico)?;
    Ok(())
}
