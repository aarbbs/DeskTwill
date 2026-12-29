//! Self-drawn BGRA fixtures. Never open a window or read the desktop.
use super::*;
use crate::frame::{Bitmap, Scene, Surface};

const CASES: &[&str] = &[
    "web",
    "dark",
    "chat",
    "shadow",
    "nested",
    "document",
    "chroma",
    "portrait",
    "faint",
    "blank",
    "empty-panel",
    "table",
    "noise",
    "two-images",
    "text",
    "travel-card",
    "photo-grain",
    "app-screen",
    "checkerboard",
    "no-boundary",
];

fn fixture(w: i32, h: i32, kind: &str, seed: i32) -> (Snapshot, Option<Rect>) {
    let origin = Rect::new(-w / 2, -79, w - w / 2, h - 79);
    let mut pixels = vec![[242u8, 242, 242, 255]; (w * h) as usize];
    let scale = (w / 960).max(1);
    let l = w * (11 + seed * 4) / 100 + 1;
    let t = h * (13 + seed * 3) / 100 + 1;
    let r = if kind == "portrait" {
        l + w * 3 / 10
    } else {
        w * (88 - seed * 3) / 100 - 1
    };
    let b = h * (87 - seed) / 100 - 1;
    let target = Rect::new(l, t, r, b);
    let mut truth = Some(Rect::new(
        origin.x + l,
        origin.y + t,
        origin.x + r,
        origin.y + b,
    ));
    let rect = |pixels: &mut [Pixel], x0: i32, y0: i32, x1: i32, y1: i32, c: Pixel| {
        for y in y0..y1 {
            pixels[(y * w + x0) as usize..(y * w + x1) as usize].fill(c);
        }
    };
    match kind {
        "dark" => pixels.fill([26, 23, 21, 255]),
        "shadow" => {
            for n in (1..=6 * scale).rev() {
                let v = (202 + n * 5 / scale) as u8;
                rect(&mut pixels, l - n, t - n, r + n, b + n, [v, v, v, 255]);
            }
        }
        "nested" => rect(
            &mut pixels,
            l / 2,
            t / 2,
            (w + r) / 2,
            (h + b) / 2,
            [221, 211, 206, 255],
        ),
        "web" | "document" | "text" => {
            for y in (12..h - 8).step_by((13 * scale) as usize) {
                let end = w * 3 / 4 + y % (w / 6);
                for x in (w / 20..end).step_by((8 * scale) as usize) {
                    if (x + y) % 5 != 0 {
                        rect(
                            &mut pixels,
                            x,
                            y,
                            x + 5 * scale,
                            (y + 6 * scale).min(h),
                            [61, 60, 56, 255],
                        );
                    }
                }
            }
            if kind == "text" {
                truth = None;
            }
        }
        "chroma" => pixels.fill([132, 132, 132, 255]),
        "blank" | "empty-panel" | "table" | "noise" | "two-images" | "checkerboard"
        | "no-boundary" => truth = None,
        _ => {}
    }
    let mut rnd = 17u32 + seed as u32;
    let card = (kind == "travel-card").then(|| {
        let snap = crate::ui::sample::scene().unwrap();
        snap.bitmap
            .crop(&snap.scene, crate::ui::sample::CARD)
            .unwrap()
    });
    for y in 0..h {
        for x in 0..w {
            let p = &mut pixels[(y * w + x) as usize];
            let inside = target.contains(crate::geometry::Point::new(x, y));
            let u = (x * 255 / w) as u8;
            let v = (y * 255 / h) as u8;
            if truth.is_none() {
                match kind {
                    "checkerboard" if (x / (scale + seed) + y / (scale + seed)) % 2 == 0 => {
                        *p = [18, 18, 18, 255]
                    }
                    "no-boundary"
                        if (x - w / 2).pow(2) + (y - h / 2).pow(2) < (h / (4 + seed)).pow(2) =>
                    {
                        *p = [40, 68, 167, 255]
                    }
                    "noise" => {
                        rnd = rnd.wrapping_mul(1664525).wrapping_add(1013904223);
                        *p = [(rnd >> 24) as u8, (rnd >> 16) as u8, (rnd >> 8) as u8, 255];
                    }
                    "table" if x % (w / 12) < scale || y % (h / 9) < scale => {
                        *p = [80, 80, 80, 255]
                    }
                    "empty-panel" if inside => *p = [98, 98, 98, 255],
                    "two-images"
                        if y >= t
                            && y < b
                            && (x >= w / 16 && x < 7 * w / 16
                                || x >= 9 * w / 16 && x < 15 * w / 16) =>
                    {
                        *p = [v, u, 90, 255]
                    }
                    _ => {}
                }
                continue;
            }
            if !inside {
                continue;
            }
            if kind == "chat" {
                let radius = 18 * scale;
                let dx = (radius - (x - l).min(r - 1 - x)).max(0);
                let dy = (radius - (y - t).min(b - 1 - y)).max(0);
                if dx * dx + dy * dy > radius * radius {
                    continue;
                }
            }
            let pattern = (((x / scale) * 7 + (y / scale) * 11 + seed * 3) % 29) as u8;
            *p = match kind {
                "travel-card" => {
                    let sx = (x - l) * 800 / (r - l);
                    let sy = (y - t) * 460 / (b - t);
                    card.as_ref().unwrap().bytes.as_chunks::<4>().0[(sy * 800 + sx) as usize]
                }
                "photo-grain" => {
                    rnd = rnd.wrapping_mul(1664525).wrapping_add(1013904223);
                    [
                        u / 2 + (rnd >> 25) as u8,
                        v / 2 + ((rnd >> 17) & 127) as u8,
                        80 + ((rnd >> 9) & 127) as u8,
                        255,
                    ]
                }
                "app-screen" if y < t + 32 * scale => [76, 49, 41, 255],
                "app-screen" if x < l + (r - l) / 4 => [113, 86, 56, 255],
                "app-screen" if x < (l + 3 * r) / 4 && y % (36 * scale) < 9 * scale => {
                    [117, 103, 95, 255]
                }
                "app-screen" => [228, 215, 204, 255],
                "chroma" => {
                    let red = 30 + u / 2;
                    let green = ((132 * 256 - 29 * 214 - 77 * red as i32) / 150) as u8;
                    [214, green, red, 255]
                }
                "document"
                    if y % (19 * scale) < 5 * scale && x > l + 24 * scale && x < r - 40 * scale =>
                {
                    [220, 229, 232, 255]
                }
                "document" => [86, 60, 43, 255],
                "faint" => [232 + pattern % 6, 235, 234, 255],
                _ => [38 + u / 2 + pattern, 60 + v / 2, 180 - u / 3 + pattern, 255],
            };
        }
    }
    let bitmap = Bitmap {
        width: w as u32,
        height: h as u32,
        bytes: pixels.into_flattened(),
    };
    (
        Snapshot {
            scene: Scene::new(origin, vec![origin], vec![]),
            bitmap,
            composed: vec![],
        },
        truth,
    )
}

fn accurate(actual: Option<Rect>, expected: Option<Rect>) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(a), Some(b)) => [a.x - b.x, a.y - b.y, a.right - b.right, a.bottom - b.bottom]
            .iter()
            .all(|d| d.abs() <= 2),
        _ => false,
    }
}

#[test]
fn inset_physical_pixels_and_no_change_on_cancellation() {
    let (mut snap, expected) = fixture(640, 360, "web", 1);
    let desk = snap.scene.desktop;
    let roi = Rect::new(desk.x + 31, desk.y + 9, desk.right - 12, desk.bottom - 7);
    let request = Request::new();
    assert_eq!(request.detect(&snap, roi), expected);
    request.cancel();
    assert_eq!(request.detect(&snap, roi), None);
    snap.scene = Scene::new(
        desk,
        vec![desk],
        vec![Surface {
            rect: expected.unwrap(),
            exclusion: Some(1),
            ..Default::default()
        }],
    );
    assert!(!eligible(&snap, roi));
    assert_eq!(Request::new().detect(&snap, roi), None);
}

#[test]
fn illustrated_travel_card() {
    let snap = crate::ui::sample::scene().unwrap();
    assert_eq!(
        Request::new().detect(&snap, snap.scene.desktop),
        Some(crate::ui::sample::CARD)
    );
    assert_eq!(
        Request::new().detect(&snap, Rect::new(105, 113, 995, 612)),
        Some(crate::ui::sample::CARD)
    );
}

#[test]
fn clear_pictures_and_negative_controls() {
    for kind in [
        "dark",
        "chat",
        "nested",
        "shadow",
        "portrait",
        "chroma",
        "noise",
        "empty-panel",
        "blank",
        "two-images",
        "table",
    ] {
        let (snap, expected) = fixture(960, 540, kind, 1);
        let result = Request::new().detect(&snap, snap.scene.desktop);
        assert!(
            accurate(result, expected),
            "{kind} {result:?} vs {expected:?}"
        );
    }
}

#[test]
fn boundaries_and_timeouts_are_conservative() {
    let (mut snap, _) = fixture(640, 360, "dark", 0);
    let d = snap.scene.desktop;
    let expired = Request {
        started: Instant::now() - BUDGET,
        ..Request::new()
    };
    assert_eq!(expired.detect(&snap, d), None);
    assert!(!eligible(&snap, Rect::new(d.x, d.y, d.x + 33, d.bottom)));
    assert!(!eligible(&snap, Rect::new(d.x - 1, d.y, d.right, d.bottom)));
    snap.scene.monitors = vec![
        Rect::new(d.x, d.y, 0, d.bottom),
        Rect::new(0, d.y, d.right, d.bottom),
    ];
    assert!(!eligible(&snap, d));
    assert_eq!(Request::new().detect(&snap, d), None);
}

#[test]
fn keep_soft_shadows_out_of_small_selections() {
    for (w, h) in [(360, 240), (640, 360), (960, 540), (1280, 720)] {
        for seed in 0..4 {
            let (snap, expected) = fixture(w, h, "shadow", seed);
            assert_eq!(
                Request::new().detect(&snap, snap.scene.desktop),
                expected,
                "{w}x{h} #{seed}"
            );
        }
    }
}

#[test]
#[ignore = "explicit build.ps1 -Benchmark"]
fn benchmark_1080p() {
    benchmark(1920, 1080);
}

#[test]
#[ignore = "explicit build.ps1 -Benchmark"]
fn benchmark_4k() {
    benchmark(3840, 2160);
}

fn benchmark(w: i32, h: i32) {
    let mut times = Vec::new();
    let mut positives = 0;
    let mut hits = 0;
    let mut negatives = 0;
    let mut false_positives = 0;
    let mut late = 0;
    let mut cold = 0;
    for &kind in CASES {
        let mut good = 0;
        let mut peak = 0;
        for seed in 0..4 {
            let (snap, expected) = fixture(w, h, kind, seed);
            let mut first = None;
            for iteration in 0..6 {
                let request = Request::new();
                let result = request.detect(std::hint::black_box(&snap), snap.scene.desktop);
                let us = request.started.elapsed().as_micros();
                peak = peak.max(us);
                late += usize::from(us >= 50_000);
                if cold == 0 {
                    cold = us;
                } else {
                    times.push(us);
                }
                if iteration == 0 {
                    first = result;
                    good += usize::from(accurate(result, expected));
                    if expected.is_some() {
                        positives += 1;
                        hits += usize::from(accurate(result, expected));
                    } else {
                        negatives += 1;
                        false_positives += usize::from(result.is_some());
                    }
                    if !accurate(result, expected) {
                        println!("MISS {w} {kind} #{seed} {result:?} expected {expected:?}");
                    }
                } else if result != first {
                    println!("VARIATION {w} {kind} #{seed} {us} us {result:?}");
                }
            }
        }
        println!("CROP {w} {kind} correct={good}/4 max_us={peak}");
    }
    times.sort_unstable();
    let quantile = |p: usize| times[(times.len() * p).div_ceil(100) - 1];
    println!(
        "CROP {w}x{h} hits={hits}/{positives} false_positive={false_positives}/{negatives} cold_us={cold} warm_n={} p50_us={} p95_us={} p99_us={} max_us={} late={late}",
        times.len(),
        quantile(50),
        quantile(95),
        quantile(99),
        quantile(100)
    );
}
