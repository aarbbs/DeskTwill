//! Opt-in notifications. Neither the test harness nor MCP opens the system clipboard.
use crate::{
    frame::Bitmap,
    store::{Clip, MAX_PIXELS, MAX_TEXT},
};
use anyhow::{Result, ensure};

fn decode_text(data: &[u8], skip: &mut Option<&'static str>) -> Option<Clip> {
    let units = data.as_chunks::<2>().0;
    let end = units.iter().position(|v| *v == [0, 0])?;
    let text = String::from_utf16(
        &units[..end]
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>(),
    )
    .ok()?;
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.len() > MAX_TEXT {
        *skip = Some("文字超过 1 MiB");
        return None;
    }
    (!text.trim().is_empty()).then_some(Clip::Text(text))
}

fn decode_dib(data: &[u8], skip: &mut Option<&'static str>) -> Option<Clip> {
    // Accept only uncompressed, non-paletted BGR/BGRX with a known header.
    let header = data.get(..40)?;
    let field = |i: usize| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    let offset = field(0) as usize;
    let width = field(4);
    let rows = field(8) as i32;
    let height = rows.unsigned_abs();
    let bits = field(12) >> 16;
    if width as u64 * height as u64 > MAX_PIXELS {
        *skip = Some("图片超过 1600 万像素");
        return None;
    }
    if !matches!(offset, 40 | 108 | 124)
        || width == 0
        || height == 0
        || field(12) as u16 != 1
        || !matches!(bits, 24 | 32)
        || field(16) != 0
        || field(32) != 0
    {
        return None;
    }
    let step = (bits / 8) as usize;
    let stride = (width as usize * step).next_multiple_of(4);
    let pixels = data.get(offset..offset + height as usize * stride)?;
    let mut bytes = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        let row = if rows < 0 { y } else { height as usize - 1 - y };
        let start = row * stride;
        for p in pixels[start..start + width as usize * step].chunks_exact(step) {
            bytes.extend_from_slice(&[p[0], p[1], p[2], 255]);
        }
    }
    Some(Clip::Image(Bitmap {
        width,
        height,
        bytes,
    }))
}

fn decode_png(data: &[u8], skip: &mut Option<&'static str>) -> Option<Clip> {
    use image::ImageDecoder;
    let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(data)).ok()?;
    let (width, height) = decoder.dimensions();
    if width as u64 * height as u64 > MAX_PIXELS {
        *skip = Some("图片超过 1600 万像素");
        return None;
    }
    let mut image = image::DynamicImage::from_decoder(decoder)
        .ok()?
        .into_rgba8();
    for px in image.pixels_mut() {
        px.0.swap(0, 2);
    }
    Some(Clip::Image(Bitmap {
        width,
        height,
        bytes: image.into_raw(),
    }))
}

#[cfg(test)]
pub(crate) static COPIED_TEXT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn copy_private(owner: windows_sys::Win32::Foundation::HWND, text: String) -> Result<u32> {
    #[cfg(test)]
    {
        copy(owner, Clip::Text(text))?;
        Ok(0)
    }
    #[cfg(not(test))]
    crate::output::copy_private(owner, &text)
}

pub fn replay(owner: windows_sys::Win32::Foundation::HWND, clip: Clip) -> Result<()> {
    #[cfg(test)]
    return copy(owner, clip);
    #[cfg(not(test))]
    crate::output::replay(owner, &clip)
}

pub fn copy(owner: windows_sys::Win32::Foundation::HWND, clip: Clip) -> Result<()> {
    match clip {
        Clip::Text(text) => {
            ensure!(!text.is_empty(), "没有可复制的文字");
            #[cfg(not(test))]
            crate::output::copy_text(owner, &text)?;
            #[cfg(test)]
            {
                *COPIED_TEXT.lock().unwrap() = Some(text);
            }
        }
        Clip::Image(image) => {
            ensure!(!image.bytes.is_empty(), "没有可复制的图片");
            #[cfg(not(test))]
            crate::output::copy(owner, &image)?;
        }
    }
    #[cfg(test)]
    let _ = owner;
    Ok(())
}

#[cfg(not(test))]
pub use listener::Listener;

#[cfg(not(test))]
mod listener {
    use super::*;
    use crate::store::Store;
    use std::{path::PathBuf, ptr::null_mut, sync::mpsc, thread, time::Duration};
    use windows_sys::{
        Win32::{
            System::{
                DataExchange::*,
                Memory::*,
                Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT},
                Threading::GetCurrentThreadId,
            },
            UI::WindowsAndMessaging::*,
        },
        core::w,
    };

    // Only a single wake-up needs to wait for the UI, even during a burst.
    // Retain the count of skipped writes without queueing clipboard contents.
    #[derive(Default)]
    pub struct Changes {
        pub changed: bool,
        pub skipped: usize,
        pub reason: Option<&'static str>,
    }

    pub struct Listener(u32);

    impl Drop for Listener {
        fn drop(&mut self) {
            unsafe {
                PostThreadMessageW(self.0, WM_QUIT, 0, 0);
            }
        }
    }

    impl Listener {
        pub fn start(
            dir: PathBuf,
            session: crate::store::Session,
            changes: async_channel::Sender<std::sync::Arc<std::sync::Mutex<Changes>>>,
        ) -> Result<Self> {
            let (ready, wait) = mpsc::sync_channel(1);
            thread::Builder::new()
                .name("clipboard".into())
                .spawn(move || {
                    let Ok(db) = Store::open(&dir) else {
                        return;
                    };
                    let mut db = db.with_session(session);
                    unsafe {
                        let window = CreateWindowExW(
                            0,
                            w!("STATIC"),
                            null_mut(),
                            0,
                            0,
                            0,
                            0,
                            0,
                            HWND_MESSAGE,
                            null_mut(),
                            null_mut(),
                            null_mut(),
                        );
                        if window.is_null() {
                            return;
                        }
                        let pending =
                            std::sync::Arc::new(std::sync::Mutex::new(Changes::default()));
                        let mut last = GetClipboardSequenceNumber();
                        if AddClipboardFormatListener(window) != 0
                            && ready.send(GetCurrentThreadId()).is_ok()
                        {
                            let mut msg = MSG::default();
                            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                                if msg.message != WM_CLIPBOARDUPDATE {
                                    DispatchMessageW(&msg);
                                    continue;
                                }
                                let current = GetClipboardSequenceNumber();
                                if current == last || current == 0 {
                                    continue;
                                }
                                last = current;
                                let mut skip = None;
                                let result = (|| {
                                    let Some(generation) = db.recording()? else {
                                        return Ok(false);
                                    };
                                    let Some((clip, source)) = read(current, &mut skip) else {
                                        return Ok(false);
                                    };
                                    db.record_source(generation, clip, source)
                                })();
                                if skip.is_some() || !matches!(result, Ok(false)) {
                                    let mut batch = pending.lock().unwrap();
                                    if let Some(reason) = result.map_or(Some("写入失败"), |_| skip)
                                    {
                                        batch.skipped += 1;
                                        batch.reason = Some(reason);
                                    } else {
                                        batch.changed = true;
                                    }
                                    drop(batch);
                                    let _ = changes.try_send(pending.clone());
                                }
                            }
                        }
                        RemoveClipboardFormatListener(window);
                        DestroyWindow(window);
                    }
                })?;
            Ok(Self(wait.recv()?))
        }
    }

    struct Open;
    impl Drop for Open {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }

    impl Open {
        fn data(
            &self,
            format: u32,
            limit: usize,
            skip: &mut Option<&'static str>,
        ) -> Option<Vec<u8>> {
            unsafe {
                let handle = GetClipboardData(format);
                if handle.is_null() {
                    return None;
                }
                let size = GlobalSize(handle);
                if size > limit {
                    *skip = Some(if format == CF_UNICODETEXT as u32 {
                        "文字超过读取上限"
                    } else {
                        "图片超过读取上限"
                    });
                    return None;
                }
                if size == 0 {
                    return None;
                }
                let ptr = GlobalLock(handle);
                if ptr.is_null() {
                    return None;
                }
                let data = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
                GlobalUnlock(handle);
                Some(data)
            }
        }
    }

    fn read(sequence: u32, skip: &mut Option<&'static str>) -> Option<(Clip, &'static str)> {
        let mut retries = 5;
        unsafe {
            while OpenClipboard(null_mut()) == 0 {
                if retries == 0 {
                    return None;
                }
                retries -= 1;
                thread::sleep(Duration::from_millis(15));
            }
            let open = Open;
            if sequence != GetClipboardSequenceNumber() || crate::output::is_replay(sequence) {
                return None;
            }
            let available = |format| IsClipboardFormatAvailable(format) != 0;
            let exclude =
                RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
            let confidential = RegisterClipboardFormatW(w!("Clipboard Viewer Ignore"));
            let allow = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
            // Never fall through to another format if the source opts out.
            if [exclude, confidential, allow].contains(&0)
                || available(CF_HDROP as u32)
                || available(exclude)
                || available(confidential)
                || (available(allow)
                    && open.data(allow, 64, &mut None)?.get(..4)? != 1u32.to_le_bytes())
            {
                return None;
            }
            let png = RegisterClipboardFormatW(w!("PNG"));
            let limit = (MAX_PIXELS * 4) as usize + 4096;
            if png != 0 && available(png) {
                let bytes = open.data(png, limit, skip)?;
                drop(open);
                Some((decode_png(&bytes, skip)?, "PNG"))
            } else if available(CF_DIB as u32) {
                let bytes = open.data(CF_DIB as u32, limit, skip)?;
                drop(open);
                let clip = decode_dib(&bytes, skip)?;
                Some((
                    clip,
                    if bytes[14] == 24 {
                        "DIB 24 位"
                    } else {
                        "DIB 32 位"
                    },
                ))
            } else if available(CF_UNICODETEXT as u32) {
                let bytes = open.data(CF_UNICODETEXT as u32, MAX_TEXT * 4 + 16, skip)?;
                drop(open);
                Some((decode_text(&bytes, skip)?, ""))
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output;

    #[test]
    fn oversize_is_distinct_from_unsupported() {
        let mut reason = None;
        assert!(decode_dib(&[], &mut reason).is_none());
        assert_eq!(reason, None);
        let mut dib = [0; 40];
        dib[4..8].copy_from_slice(&5000_u32.to_le_bytes());
        dib[8..12].copy_from_slice(&5000_u32.to_le_bytes());
        assert!(decode_dib(&dib, &mut reason).is_none());
        assert_eq!(reason, Some("图片超过 1600 万像素"));
        let bytes = output::unicode_bytes(&"字".repeat(MAX_TEXT / 3 + 1));
        assert!(decode_text(&bytes, &mut reason).is_none());
        assert_eq!(reason, Some("文字超过 1 MiB"));
    }

    #[test]
    fn supported_formats_round_trip_without_accessing_the_clipboard() {
        let Clip::Text(text) =
            decode_text(&output::unicode_bytes("多行🙂\n文本"), &mut None).unwrap()
        else {
            panic!()
        };
        assert_eq!(text, "多行🙂\n文本");
        assert!(decode_text(&[1, 2], &mut None).is_none());
        let image = Bitmap {
            width: 1,
            height: 2,
            bytes: vec![1, 2, 3, 255, 4, 5, 6, 255],
        };
        let mut dib = output::dib(&image);
        let Clip::Image(copy) = decode_dib(&dib, &mut None).unwrap() else {
            panic!()
        };
        assert_eq!(copy.bytes, image.bytes);
        dib[8..12].copy_from_slice(&(-2i32).to_le_bytes());
        dib[14] = 24;
        let Clip::Image(top_down) = decode_dib(&dib, &mut None).unwrap() else {
            panic!()
        };
        assert_eq!(top_down.bytes, [4, 5, 6, 255, 1, 2, 3, 255]);
        assert!(decode_dib(&dib[..47], &mut None).is_none());
        dib[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_dib(&dib, &mut None).is_none());
        assert!(decode_png(&dib, &mut None).is_none());
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1, 1, image::Rgba([8, 9, 10, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let Clip::Image(decoded) = decode_png(png.get_ref(), &mut None).unwrap() else {
            panic!()
        };
        assert_eq!(decoded.bytes, [10, 9, 8, 255]);
    }
}
