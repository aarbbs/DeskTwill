use super::*;
use crate::store::lab;
#[test]
#[ignore = "explicit build.ps1 -Benchmark"]
fn performance_baseline() -> Result<()> {
    let manifest = sample_index(true).plugins.remove(0);
    lab::measure("echo-cold", 1, |_| {
        ensure!(manifest.run(PATCH, "测试")? == "测试");
        Ok(())
    })?;
    for n in [1024, 16384, MAX_INPUT] {
        let input = "x".repeat(n);
        lab::measure(&format!("echo-{n}"), 30, |_| {
            ensure!(manifest.run(PATCH, &input)? == input);
            Ok(())
        })?;
    }
    lab::benchmark()
}
#[test]
#[ignore = "explicit build.ps1 -SeedPreview"]
fn seed_preview() -> Result<()> {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".local/inspect-10000/DeskTwill");
    seed(&dir, crate::store::MAX_HISTORY as usize)?;
    println!("Run dist/DeskTwill.exe --preview to inspect this profile");
    Ok(())
}

#[test]
fn preview_is_isolated_and_does_not_install_packages() -> Result<()> {
    let root = tempfile::tempdir()?;
    seed(root.path(), 40)?;
    ensure!(seed(root.path(), 40).is_err());
    Ok(())
}

fn seed(dir: &std::path::Path, n: usize) -> Result<()> {
    let db = lab::preview(dir, n)?;
    let mut depot = Depot::load(&db)?;
    let catalog = Catalog::parse(include_bytes!("../../../../market/index.json"))?;
    depot.refresh(&db, catalog)?;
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
    ensure!(verify.index(crate::store::Filter::Notes, "")?.len() == 30);
    ensure!(verify.packages()?.is_empty());
    println!("Seeded {} bytes", text.stored.bytes + images.stored.bytes);
    Ok(())
}
