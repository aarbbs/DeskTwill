use crate::frame::Bitmap;
use anyhow::{Context, Result, ensure};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use std::{
    ffi::OsString,
    io::{BufWriter, Write},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use windows_sys::{
    Win32::{
        Foundation::{GlobalFree, HGLOBAL, HWND},
        System::{DataExchange::*, Memory::*, Ole::CF_DIB},
        UI::Controls::Dialogs::*,
    },
    core::w,
};

/// A conventional bottom-up 32-bit CF_DIB. Each row is already DWORD-aligned.
pub(crate) fn dib(image: &Bitmap) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(40 + image.bytes.len());
    for field in [
        40,
        image.width,
        image.height,
        1 | (32 << 16),
        0,
        image.bytes.len() as u32,
        0,
        0,
        0,
        0,
    ] {
        bytes.extend(field.to_le_bytes());
    }
    for row in image.bytes.rchunks_exact(image.width as usize * 4) {
        bytes.extend_from_slice(row);
    }
    bytes
}

struct Block(HGLOBAL);
impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.0);
        }
    }
}
struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

fn prepare_clipboard(image: &Bitmap) -> Result<Block> {
    allocate(&dib(image))
}
fn allocate(data: &[u8]) -> Result<Block> {
    unsafe {
        let block = Block(GlobalAlloc(GMEM_MOVEABLE, data.len()));
        ensure!(!block.0.is_null(), "无法分配剪贴板内存");
        let dest = GlobalLock(block.0);
        ensure!(!dest.is_null(), "无法锁定剪贴板内存");
        std::ptr::copy_nonoverlapping(data.as_ptr(), dest.cast(), data.len());
        GlobalUnlock(block.0);
        Ok(block)
    }
}

pub fn copy(owner: HWND, image: &Bitmap) -> Result<()> {
    let block = prepare_clipboard(image)?;
    publish_block(owner, block, CF_DIB as u32, false)
}

pub fn unicode_bytes(text: &str) -> Vec<u8> {
    text.replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(not(test))]
pub fn copy_text(owner: HWND, text: &str) -> Result<()> {
    let block = allocate(&unicode_bytes(text))?;
    publish_block(
        owner,
        block,
        windows_sys::Win32::System::Ole::CF_UNICODETEXT as u32,
        false,
    )
}

// Publish the sequence before CloseClipboard releases the listener. Never
// suppress the next arbitrary change or mark other apps' clipboard history.
static REPLAY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(not(test))]
pub fn replay(owner: HWND, clip: &crate::store::Clip) -> Result<()> {
    use crate::store::Clip;
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
    let (block, format) = match clip {
        Clip::Text(text) => (allocate(&unicode_bytes(text))?, CF_UNICODETEXT),
        Clip::Image(image) => (prepare_clipboard(image)?, CF_DIB),
    };
    publish_block(owner, block, format as u32, true)
}

pub fn is_replay(sequence: u32) -> bool {
    sequence != 0 && REPLAY.load(std::sync::atomic::Ordering::Acquire) == sequence
}

fn publish_block(owner: HWND, block: Block, format: u32, replay: bool) -> Result<()> {
    publish(owner, block, format, replay, None).map(drop)
}

#[cfg(not(test))]
pub fn copy_private(owner: HWND, text: &str) -> Result<u32> {
    let exclude =
        unsafe { RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")) };
    ensure!(exclude != 0);
    publish(
        owner,
        allocate(&unicode_bytes(text))?,
        windows_sys::Win32::System::Ole::CF_UNICODETEXT as u32,
        true,
        Some((exclude, allocate(&[1])?)),
    )
}

// Check both sequence and owner while holding the clipboard. A later copy,
// even from this same window, always wins.
pub fn expire_private(owner: usize, sequence: u32) {
    #[cfg(test)]
    let _ = (owner, sequence);
    #[cfg(not(test))]
    unsafe {
        if sequence != 0
            && GetClipboardSequenceNumber() == sequence
            && OpenClipboard(std::ptr::null_mut()) != 0
        {
            let _open = Clipboard;
            if GetClipboardSequenceNumber() == sequence && GetClipboardOwner() as usize == owner {
                EmptyClipboard();
            }
        }
    }
}

fn publish(
    owner: HWND,
    block: Block,
    format: u32,
    replay: bool,
    marker: Option<(u32, Block)>,
) -> Result<u32> {
    unsafe {
        for attempt in 0..6 {
            if OpenClipboard(owner) != 0 {
                let _open = Clipboard;
                ensure!(EmptyClipboard() != 0, "无法清空剪贴板");
                if let Some((tag, marker)) = marker {
                    ensure!(
                        !SetClipboardData(tag, marker.0).is_null(),
                        "无法排除剪贴板历史"
                    );
                    std::mem::forget(marker);
                }
                ensure!(
                    !SetClipboardData(format, block.0).is_null(),
                    "无法写入剪贴板"
                );
                std::mem::forget(block); // The system now owns the movable allocation.
                let sequence = GetClipboardSequenceNumber();
                if replay {
                    REPLAY.store(sequence, std::sync::atomic::Ordering::Release);
                }
                return Ok(sequence);
            }
            if attempt < 5 {
                thread::sleep(Duration::from_millis(15));
            }
        }
    }
    anyhow::bail!("剪贴板正忙，请重试")
}

pub fn save_path(owner: HWND) -> Result<Option<PathBuf>> {
    choose_path(owner, None)
}

pub fn choose_path(owner: HWND, format: Option<crate::video::Format>) -> Result<Option<PathBuf>> {
    use crate::video::Format;
    let ext = format.map_or("png", Format::extension);
    let mut path = vec![0u16; 32768];
    let name = format!(
        "DeskTwill-{}.{ext}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs()
    );
    for (dest, c) in path.iter_mut().zip(name.encode_utf16()) {
        *dest = c;
    }
    let mut ofn = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: if format.is_some() {
            w!("保存录屏")
        } else {
            w!("另存截图")
        },
        lpstrFilter: match format {
            Some(Format::Mp4) => w!("MP4 视频 (*.mp4)\0*.mp4\0"),
            Some(Format::Mkv) => w!("MKV 视频 (*.mkv)\0*.mkv\0"),
            Some(Format::Mov) => w!("MOV 视频 (*.mov)\0*.mov\0"),
            None => w!("PNG 图片 (*.png)\0*.png\0"),
        },
        nFilterIndex: 1,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrDefExt: match format {
            Some(Format::Mp4) => w!("mp4"),
            Some(Format::Mkv) => w!("mkv"),
            Some(Format::Mov) => w!("mov"),
            None => w!("png"),
        },
        Flags: OFN_OVERWRITEPROMPT
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_EXPLORER
            | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut ofn) } == 0 {
        let code = unsafe { CommDlgExtendedError() };
        ensure!(code == 0, "无法打开保存对话框（{code}）");
        return Ok(None);
    }
    let end = path.iter().position(|ch| *ch == 0).context("路径过长")?;
    let path = PathBuf::from(OsString::from_wide(&path[..end]));
    ensure!(
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext)),
        "请使用 .{ext} 扩展名"
    );
    Ok(Some(path))
}

pub fn save_png(path: &Path, mut image: Bitmap) -> Result<()> {
    // Keep the original intact if encoding or writing fails after overwrite confirmation.
    let parent = path.parent().context("没有可用的目标目录")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).context("无法在目标目录中创建文件")?;
    for pixel in image.bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let mut writer = BufWriter::new(&mut temp);
    PngEncoder::new(&mut writer).write_image(
        &image.bytes,
        image.width,
        image.height,
        ExtendedColorType::Rgba8,
    )?;
    writer.flush()?;
    drop(writer);
    temp.persist(path)
        .context("写入失败，请检查文件占用或目录权限")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_only_suppresses_its_own_notification() {
        use std::sync::atomic::Ordering;
        REPLAY.store(56, Ordering::Release);
        assert!(!is_replay(55));
        assert!(is_replay(56));
        assert!(!is_replay(57));
        REPLAY.store(0, Ordering::Release);
        assert!(!is_replay(0));
    }

    #[test]
    fn unicode_clipboard_round_trip_without_publishing() {
        let data = unicode_bytes("中文🙂\nHello");
        let block = allocate(&data).unwrap();
        unsafe {
            let ptr = GlobalLock(block.0).cast::<u16>();
            assert!(!ptr.is_null());
            let units = std::slice::from_raw_parts(ptr, data.len() / 2);
            assert_eq!(String::from_utf16(units).unwrap(), "中文🙂\r\nHello\0");
            GlobalUnlock(block.0);
        }
    }
    #[test]
    fn windows_movable_dib_allocation() {
        let b = Bitmap {
            width: 2,
            height: 2,
            bytes: vec![9, 8, 7, 255, 6, 5, 4, 255, 3, 2, 1, 255, 0, 1, 2, 255],
        };
        let block = prepare_clipboard(&b).unwrap();
        unsafe {
            assert!(GlobalSize(block.0) >= 56);
            let data = GlobalLock(block.0);
            assert!(!data.is_null());
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), 56);
            assert_eq!(bytes[4..12], [2, 0, 0, 0, 2, 0, 0, 0]);
            assert_eq!(
                bytes[40..],
                [3, 2, 1, 255, 0, 1, 2, 255, 9, 8, 7, 255, 6, 5, 4, 255]
            );
            GlobalUnlock(block.0);
        }
    }

    #[test]
    fn dib_header_and_bottom_up_rows() {
        let b = Bitmap {
            width: 1,
            height: 2,
            bytes: vec![1, 2, 3, 255, 4, 5, 6, 255],
        };
        let data = dib(&b);
        assert_eq!(data.len(), 48);
        assert_eq!(data[12..16], [1, 0, 32, 0]);
        assert_eq!(data[40..], [4, 5, 6, 255, 1, 2, 3, 255]);
    }

    #[test]
    fn png_round_trip_in_project() {
        let b = Bitmap {
            width: 2,
            height: 1,
            bytes: vec![1, 2, 3, 255, 4, 5, 6, 255],
        };
        let test_dir =
            tempfile::tempdir_in(std::env::current_exe().unwrap().parent().unwrap()).unwrap();
        let path = test_dir.path().join("裁剪测试.png");
        std::fs::write(&path, b"old contents").unwrap();
        save_png(&path, b).unwrap();
        let read = image::open(&path).unwrap().into_rgba8();
        std::fs::remove_file(path).unwrap();
        assert_eq!(read.dimensions(), (2, 1));
        assert_eq!(read.into_raw(), [3, 2, 1, 255, 6, 5, 4, 255]);
    }
}
