//! Shared by the host and the isolated MCP build. Never run a downloaded tool at build time.
use sha2::{Digest, Sha256};
use std::{env, fs, io, path::Path, process::Command};

const VERSION: &str = "9.1";
const SHA256: &str = "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd";

pub fn bundle(root: &str) {
    let name = format!("ffmpeg-{VERSION}-essentials_build");
    let cache = Path::new(root).join(".local");
    fs::create_dir_all(&cache).unwrap();
    let archive = cache.join(format!("{name}.zip"));
    println!("cargo:rerun-if-changed={}", archive.display());
    println!("cargo:rerun-if-changed={root}/scripts/ffmpeg.rs");
    let out = std::path::PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let download = out.join("ffmpeg.zip");
    let source = if archive.is_file() {
        &archive
    } else {
        let url = format!("https://www.gyan.dev/ffmpeg/builds/packages/{name}.zip");
        let curl = Path::new(&env::var_os("SystemRoot").unwrap()).join("System32/curl.exe");
        assert!(
            Command::new(curl)
                .args(["-q", "-fsSL", "--proto", "=https", "--retry", "2", "-o"])
                .arg(&download)
                .arg(&url)
                .status()
                .unwrap()
                .success(),
            "Cannot download {url}. Cache the verified archive at {}",
            archive.display()
        );
        &download
    };
    let bytes = fs::read(source).unwrap();
    assert_eq!(
        Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        SHA256,
        "Unexpected FFmpeg archive at {}",
        source.display()
    );
    if source == &download {
        fs::rename(source, &archive).unwrap();
    }
    // Keep only the two original deflate streams. No ffplay, ffprobe or archive paths.
    let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes)).unwrap();
    for (member, target) in [
        ("bin/ffmpeg.exe", "ffmpeg.deflate"),
        ("LICENSE", "license.deflate"),
    ] {
        let mut entry = zip
            .get_raw_by_raw_name(format!("{name}/{member}").as_bytes())
            .unwrap();
        assert_eq!(entry.compression(), zip::CompressionMethod::DEFLATE);
        let mut file = fs::File::create(out.join(target)).unwrap();
        assert_eq!(
            io::copy(&mut entry, &mut file).unwrap(),
            entry.compressed_size()
        );
    }
}
