//! Frozen v0.2 algorithm, applied to the exact same in-memory bitmap as v0.4.
use super::*;
use std::time::Instant;
fn compact_cjk(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == ' '
            && out.ends_with(|c: char| !c.is_ascii())
            && chars.peek().is_some_and(|c| !c.is_ascii())
        {
            continue;
        }
        out.push(ch);
    }
    out
}

fn baseline(b: Bitmap, english: bool) -> Result<String> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.context("无法启动 Windows 文字识别")?;
    let _runtime = Runtime;
    let languages = OcrEngine::AvailableRecognizerLanguages().context("无法获取本机 OCR 语言包")?;
    let prefix = if english { "en-" } else { "zh-" };
    let language = languages
        .into_iter()
        .find(|lang| {
            lang.LanguageTag()
                .is_ok_and(|t| t.to_string().starts_with(prefix))
        })
        .with_context(|| {
            format!(
                "请在 Windows 语言设置中安装{} OCR 语言包",
                if english { "英文" } else { "中文" }
            )
        })?;
    let engine = OcrEngine::TryCreateFromLanguage(&language).context("无法创建本机 OCR 引擎")?;
    let max = OcrEngine::MaxImageDimension()?;
    ensure!(
        b.width.max(b.height) <= max,
        "识别区域过大，请缩小至 {max} 像素以内"
    );
    let data = CryptographicBuffer::CreateFromByteArray(&b.bytes)?;
    let image = SoftwareBitmap::CreateCopyFromBuffer(
        &data,
        BitmapPixelFormat::Bgra8,
        b.width as i32,
        b.height as i32,
    )?;
    let result = engine
        .RecognizeAsync(&image)?
        .join()
        .context("识别失败，请选择更清晰的文字")?;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        let text = line.Text()?.to_string();
        lines.push(if english { text } else { compact_cjk(&text) });
    }
    let result = lines.join("\n");
    ensure!(
        !result.trim().is_empty(),
        "没有识别到文字，请调整范围或更换语言"
    );
    ensure!(result.len() <= 16_384, "识别结果过长，请分区提取");
    Ok(result)
}

fn diff(a: &str, b: &str) -> usize {
    let mut prev = (0..=b.chars().count()).collect::<Vec<_>>();
    for (i, x) in a.chars().enumerate() {
        let mut next = vec![i + 1];
        for (j, y) in b.chars().enumerate() {
            next.push(
                (prev[j] + usize::from(x != y))
                    .min(next[j] + 1)
                    .min(prev[j + 1] + 1),
            );
        }
        prev = next;
    }
    *prev.last().unwrap()
}
fn plain(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
fn sample(body: &str, font: i32, bg: u8, fg: u8) -> Bitmap {
    let width = 540;
    let height = (body.lines().count() as u32 * font as u32 * 3 / 2 + 34).max(86);
    let mut b = Bitmap {
        width,
        height,
        bytes: [bg, bg, bg, 255].repeat((width * height) as usize),
    };
    crate::annotation::sample_text(
        &mut b,
        crate::geometry::Rect::new(0, 0, width as i32, height as i32),
        crate::geometry::Point::new(18, 14),
        body,
        font,
        fg as u32 * 0x10101,
    )
    .unwrap();
    b
}
#[test]
#[ignore = "local A/B benchmark requires Chinese and English OCR packs"]
fn recognition_comparison() {
    let cases = [
        ("Chinese", "海岸漫游 北京\n明天上午集合", 28, 255, 20),
        ("English", "Hello World 2026\nVersion 3.0", 19, 255, 12),
        (
            "Mixed",
            "项目 DeskTwill 2026\n版本 v1.2 已发布",
            17,
            250,
            24,
        ),
        ("Small", "会议时间 09:30\n请提前十分钟到达", 12, 255, 50),
        ("Low contrast", "今日天气晴朗\n适合户外活动", 14, 233, 188),
        ("Dark", "深色模式\nWindows 11", 15, 27, 225),
        ("Punctuation", "你好，世界！\n日期：12月25日。", 22, 245, 20),
        (
            "Paragraphs",
            "第一段正文\n第二行内容\n\n下一段文字",
            18,
            255,
            30,
        ),
        (
            "Very small",
            "路径 D:\\图册\\2026\n订单编号 AB-012345",
            9,
            35,
            120,
        ),
    ];
    let mut totals = [0usize; 9];
    let mut report = String::from(
        "# Windows OCR 同图对照\n\n每格依次为非空白字符编辑距离、含空白编辑距离、耗时毫秒。↵ 表示换行。空结果也计错。两版使用同一进程、同一批位图，先预热两种引擎，每项取三次中位数。旧版使用默认中文，新版自动选择。耗时包含预处理及引擎创建，不含制图和界面操作。\n\n|用例|原文|0.2 结果|0.2 数据|0.4 结果|0.4 数据|新引擎|\n|---|---|---|---|---|---|---|\n",
    );
    let _ = baseline(fixture(), false);
    let _ = baseline(fixture(), true);
    for (name, truth, px, bg, fg) in cases {
        let b = sample(truth, px, bg, fg);
        #[cfg(feature = "visual-tests")]
        {
            std::fs::create_dir_all(".local/previews/ocr-tests").unwrap();
            crate::output::save_png(
                std::path::Path::new(&format!(
                    ".local/previews/ocr-tests/{}.png",
                    name.replace(' ', "-")
                )),
                b.clone(),
            )
            .unwrap();
        }
        let mut run = |new: bool| {
            let mut time = [0; 3];
            let mut out = String::new();
            let mut tag = String::new();
            for t in &mut time {
                let now = Instant::now();
                out = if new {
                    recognize(b.clone(), Language::Auto)
                        .map(|r| {
                            tag = r.tag;
                            r.text
                        })
                        .unwrap_or_default()
                } else {
                    baseline(b.clone(), false).unwrap_or_default()
                };
                *t = now.elapsed().as_millis() as usize;
            }
            time.sort();
            let errors = diff(&plain(truth), &plain(&out));
            let with_spaces = diff(truth, &out);
            let i = usize::from(new) * 4;
            totals[i] += errors;
            totals[i + 1] += with_spaces;
            totals[i + 2] += time[1];
            totals[i + 3] += usize::from(
                out.lines()
                    .map(str::is_empty)
                    .eq(truth.lines().map(str::is_empty)),
            );
            (
                out.replace('\n', "↵"),
                format!("{} / {} / {}", errors, with_spaces, time[1]),
                tag,
            )
        };
        let (old, a, _) = run(false);
        let (new, b, tag) = run(true);
        totals[8] += plain(truth).chars().count();
        report.push_str(&format!(
            "|{name} · {px}px|{}|{old}|{a}|{new}|{b}|{tag}|\n",
            truth.replace('\n', "↵")
        ));
    }
    report.push_str(&format!("\n非空白总字符 {}。旧版与新版的非空白编辑距离为 {} 和 {}，含空白距离为 {} 和 {}，行数及空行位置一致的组数为 {} 和 {}，各组耗时中位数之和为 {} 和 {} 毫秒。\n",totals[8],totals[0],totals[4],totals[1],totals[5],totals[3],totals[7],totals[2],totals[6]));
    println!("{report}");
    if cfg!(feature = "visual-tests") {
        std::fs::write(".local/previews/OCR.md", report).unwrap();
    }
    assert!(totals[4] < totals[8]);
}
