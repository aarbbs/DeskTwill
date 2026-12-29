use super::*;
use std::time::Instant;

fn measure(label: &str, runs: usize, mut task: impl FnMut(usize) -> Result<()>) -> Result<()> {
    let mut times = Vec::new();
    for i in 0..runs {
        let now = Instant::now();
        task(i)?;
        times.push(now.elapsed().as_nanos() as f64 / 1000.);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "BENCH {label} n={runs} p50_us={:.1} p95_us={:.1} max_us={:.1}",
        times[(runs - 1) / 2],
        times[(runs * 95).div_ceil(100) - 1],
        times[runs - 1]
    );
    Ok(())
}

fn line(i: usize) -> String {
    format!(
        "DeskTwill synthetic {i:06} • 检索测试 {}",
        "abcdef01".repeat(20)
    )
}

// Seed rows directly for controlled reads and promotions.
// Fixtures have the same encrypted representation as real text records.
fn fill(db: &mut Store, n: usize) -> Result<()> {
    let tags = (0..n)
        .map(|i| db.tag(line(i).as_bytes()))
        .collect::<Result<Vec<_>>>()?;
    let tx = db.0.transaction()?;
    for (i, tag) in tags.iter().enumerate() {
        let text = line(i);
        tx.execute(
            "INSERT INTO clips(payload,preview,width,height,recency,tag,kind) VALUES(?1,?2,0,0,?3,?4,'text')",
            params![
                protect(text.as_bytes(), true)?,
                protect(text.as_bytes(), true)?,
                i as i64 + 1,
                tag
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}
#[test]
#[ignore = "explicit build.ps1 -Benchmark"]
fn performance_baseline() -> Result<()> {
    let classify = |value: &str| {
        std::hint::black_box(classify::classify(std::hint::black_box(value)));
        Ok(())
    };
    let ordinary = line(1);
    measure("classify-first", 1, |_| classify(&ordinary))?;
    measure("classify-warm", 500, |_| classify(&ordinary))?;
    let suffix = " password=synthetic";
    let worst = "a".repeat(MAX_TEXT - suffix.len()) + suffix;
    measure("classify-1MiB-tail", 30, |_| classify(&worst))?;
    for n in [100, 5000, 10000] {
        let dir = tempfile::tempdir()?;
        let mut db = Store::open(dir.path())?;
        db.set_recording(true)?;
        let gen_id = db.recording()?.unwrap();
        fill(&mut db, n)?;
        let read = Store::reader(dir.path())?;
        measure(&format!("index-{n}"), 30, |_| {
            ensure!(read.index(Filter::All, "")?.len() == n);
            Ok(())
        })?;
        measure(&format!("preview12-{n}"), 30, |_| {
            for j in 1..=12 {
                std::hint::black_box(read.preview(Filter::All, j)?);
            }
            Ok(())
        })?;
        let mut cache = SearchCache::default();
        // Common query: how long until the first ordered group of hits can be drawn?
        measure(&format!("first-batch-{n}"), 20, |_| {
            let ready = std::cell::Cell::new(false);
            read.search(
                Filter::All,
                "SYNTHETIC",
                &mut SearchCache::default(),
                || ready.get(),
                |keys| ready.set(keys.len() == 64),
            )?;
            ensure!(ready.get());
            Ok(())
        })?;
        measure(&format!("cold-search-{n}"), 20, |i| {
            cache = SearchCache::default();
            ensure!(
                read.search(
                    Filter::All,
                    &format!("SYNTHETIC {i:06}"),
                    &mut cache,
                    || false,
                    |_| {}
                )?
                .len()
                    == 1
            );
            Ok(())
        })?;
        measure(&format!("search-{n}"), 20, |i| {
            ensure!(
                read.search(
                    Filter::All,
                    &format!("SYNTHETIC {i:06}"),
                    &mut cache,
                    || false,
                    |_| {}
                )?
                .len()
                    == 1
            );
            Ok(())
        })?;
        measure(&format!("promote-oldest-{n}"), 20, |i| {
            ensure!(db.record(gen_id, Clip::Text(line(i)))?);
            Ok(())
        })?;
        measure(&format!("trim-{n}"), 30, |_| {
            Store::trim(&db.0, false, n as i64)
        })?;
        db.set_limit(n as i64, 0)?;
        measure(&format!("append-full-{n}"), 50, |i| {
            ensure!(db.record(gen_id, Clip::Text(line(i + n)))?);
            Ok(())
        })?;
        ensure!(db.excess(0)? == n as i64);
        db.0.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        println!(
            "BENCH db-{n} bytes={}",
            std::fs::metadata(database_path(dir.path()))?.len()
        );
    }
    Ok(())
}
fn preview(dir: &Path, n: usize) -> Result<Store> {
    ensure!(
        !database_path(dir).exists(),
        "Preview profile already exists"
    );
    let mut db = Store::open(dir)?;
    db.put("desktop.v1",r#"{"onboarded":true,"reviewed":["desktwill.clipboard/read.v1"],"auto_check":false,"manual_only":true,"installed_plugins":{"capture":true,"notes":true,"clipboard":true}}"#)?;
    db.set_limit(n as i64, 0)?;
    let images = n / 20;
    ensure!(db.set_category_limit(true, images.max(1) as i64, Impact::default())? == Ok(0));
    db.set_recording(true)?;
    let generation = db.recording()?.unwrap();
    for i in 1..=n {
        let item = if i % 20 == 0 {
            let mut bytes = Vec::new();
            for y in 0..96 {
                for x in 0..160 {
                    bytes.extend_from_slice(&[
                        (x + i) as u8,
                        (2 * y + i / 20) as u8,
                        (x + y + i / 256) as u8,
                        255,
                    ]);
                }
            }
            Clip::Image(Bitmap {
                width: 160,
                height: 96,
                bytes,
            })
        } else {
            let body = match i % 6 {
                0 => format!(
                    "项目周报 · 第 {i:04} 期\n交互检查 / 归档 / 回归测试\n{}",
                    "计划与进度。".repeat(60)
                ),
                1 => format!("https://example.org/tasks/{i:05}?source=preview"),
                2 => format!("订单 DT-{i:05}  数量 {}  状态 待复核", i % 9 + 1),
                3 => format!("记录 {i:05} · 中文 English 🙂\n甲\n乙\n甲\n丙"),
                4 => format!(r#"{{"id":{i},"title":"样例","done":false}}"#),
                _ => format!(
                    "终端输出 [{i:05}]\n{}",
                    "build OK\t0 warnings\n".repeat(i % 80 + 1)
                ),
            };
            Clip::Text(format!("[测试 {i:05}] {body}"))
        };
        ensure!(db.record(generation, item)?);
    }
    db.set_recording(false)?;
    for i in 1..=30 {
        db.save_note(
            None,
            &format!(
                "自查便签 {i:02}\n这是独立的测试数据。\n{}",
                "中文、emoji 🙂 与换行\n".repeat(i)
            ),
        )?;
    }
    ensure!(db.excess(0)? == (n - images) as i64 && db.index(Filter::Images, "")?.len() == images);
    ensure!(db.recording()?.is_none());
    println!(
        "PREVIEW {n} clips, {} images, 30 notes, recording off, {dir:?}",
        n / 20
    );
    Ok(db)
}

#[test]
#[ignore = "explicit build.ps1 -SeedPreview"]
fn seed_preview() -> Result<()> {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".local/inspect-10000/DeskTwill");
    seed(&dir, MAX_HISTORY as usize)?;
    println!("Run dist/DeskTwill.exe --preview to inspect this profile");
    Ok(())
}

#[test]
fn preview_is_isolated_and_never_overwrites_a_profile() -> Result<()> {
    let root = tempfile::tempdir()?;
    seed(root.path(), 40)?;
    ensure!(seed(root.path(), 40).is_err());
    Ok(())
}

fn seed(dir: &std::path::Path, n: usize) -> Result<()> {
    let db = preview(dir, n)?;
    drop(db);
    let verify = Store::open(dir)?;
    let text = verify.usage()?;
    let images = verify.category_usage(true)?;
    ensure!(
        text.stored.count + images.stored.count == n as i64
            && images.stored.count == (n / 20) as i64
            && text.limit == n as i64
            && verify.recording()?.is_none()
    );
    ensure!(verify.index(Filter::Notes, "")?.len() == 30);
    println!("Seeded {} bytes", text.stored.bytes + images.stored.bytes);
    Ok(())
}
