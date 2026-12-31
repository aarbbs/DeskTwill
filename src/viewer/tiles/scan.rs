//! PNG is sequential. Decode once, reducing pairs of rows into the next level.
//! Each level is arranged as bands of contiguous 510×32 blocks, so a viewport
//! fetch needs only a few reads even when the source is tens of thousands wide.
use super::*;
use std::{
    fs::File,
    io::{SeekFrom, Write},
    time::{Duration, Instant},
};

const STRIP: u32 = 32;

pub(super) struct Bands {
    levels: Vec<Level>,
}
struct Level {
    size: Size,
    file: Option<File>,
    strip: Vec<u8>,
    rows: u32,
    // Offset and physical row count. Uniform horizontal bands (common in
    // screenshots and plans) only need one row on disk.
    offsets: Vec<(u64, u32)>,
    half: Vec<u8>,
    block: Vec<u8>,
}

impl Level {
    fn new((w, h): Size, last: bool) -> Result<Self> {
        Ok(Self {
            size: (w, h),
            file: if last {
                None
            } else {
                Some(tempfile::tempfile()?)
            },
            strip: Vec::with_capacity((w * 4 * if last { h } else { STRIP.min(h) }) as usize),
            rows: 0,
            offsets: Vec::with_capacity(h.div_ceil(STRIP) as usize),
            half: vec![0; w.div_ceil(2) as usize * 4],
            block: Vec::new(),
        })
    }

    fn push(layers: &mut [Self], row: &[u8], opaque: bool) -> Result<()> {
        let (this, next) = layers.split_first_mut().unwrap();
        this.strip.extend_from_slice(row);
        this.rows += 1;
        let Some(file) = &mut this.file else {
            return Ok(());
        };
        let (width, height) = this.size;
        let stride = width as usize * 4;
        if this.rows % 2 == 0 || this.rows == height {
            let start = this.strip.len() - stride;
            let prev = &this.strip[start.saturating_sub(stride)..][..stride];
            let duplicate = start >= 3 * stride
                && this.strip[start - 3 * stride..start - stride] == this.strip[start - stride..];
            if !duplicate {
                halve(prev, row, &mut this.half, opaque);
            }
            Self::push(next, &this.half, opaque)?;
        }
        if this.rows.is_multiple_of(STRIP) || this.rows == height {
            let bytes = &this.strip;
            let same = bytes[stride..] == bytes[..bytes.len() - stride];
            let lines = if same { 1 } else { bytes.len() / stride };
            this.offsets.push((file.stream_position()?, lines as u32));
            for x in (0..stride).step_by(EDGE as usize * 4) {
                this.block.clear();
                let end = (x + EDGE as usize * 4).min(stride);
                for line in bytes[..lines * stride].chunks_exact(stride) {
                    this.block.extend_from_slice(&line[x..end]);
                }
                file.write_all(&this.block)?;
            }
            this.strip.clear();
        }
        Ok(())
    }
}

fn halve(a: &[u8], b: &[u8], dst: &mut [u8], opaque: bool) {
    // Alpha-weighted box filter. Transparent colors must not bleed into edges.
    for ((top, bottom), out) in a.chunks(8).zip(b.chunks(8)).zip(dst.as_chunks_mut::<4>().0) {
        let right = top.len() - 4;
        let samples = [top, &top[right..], bottom, &bottom[right..]];
        if opaque {
            for k in 0..3 {
                out[k] = ((samples.iter().map(|s| s[k] as u16).sum::<u16>() + 2) / 4) as u8;
            }
            out[3] = 255;
        } else {
            let weight = samples.iter().map(|s| s[3] as u32).sum::<u32>();
            for k in 0..3 {
                let value = samples
                    .iter()
                    .map(|s| s[k] as u32 * s[3] as u32)
                    .sum::<u32>();
                out[k] = ((value + weight / 2) / weight.max(1)) as u8;
            }
            out[3] = ((weight + 2) / 4) as u8;
        }
    }
}

impl Bands {
    pub(super) fn read(&mut self, step: u32, r: Region) -> Result<RgbaImage> {
        let level = &mut self.levels[step.trailing_zeros() as usize];
        let (w, h) = level.size;
        let file = level.file.as_mut().context("无对应缓存层。")?;
        let mut image = RgbaImage::new(r.w, r.h);
        let out: &mut [u8] = image.as_mut();
        for y in ((r.y / STRIP) * STRIP..r.y + r.h).step_by(STRIP as usize) {
            let rows = STRIP.min(h - y);
            let (base, stored) = level.offsets[(y / STRIP) as usize];
            for x in ((r.x / EDGE) * EDGE..r.x + r.w).step_by(EDGE as usize) {
                let cols = EDGE.min(w - x);
                let offset = base + u64::from(x * stored) * 4;
                file.seek(SeekFrom::Start(offset))?;
                level.block.resize((cols * stored * 4) as usize, 0);
                file.read_exact(&mut level.block)?;
                let left = x.max(r.x);
                let len = ((x + cols).min(r.x + r.w) - left) as usize * 4;
                for line in y.max(r.y)..(y + rows).min(r.y + r.h) {
                    let i = ((line - y).min(stored - 1) * cols + left - x) as usize * 4;
                    let j = ((line - r.y) * r.w + left - r.x) as usize * 4;
                    out[j..j + len].copy_from_slice(&level.block[i..i + len]);
                }
            }
        }
        Ok(image)
    }
}

fn check_space(size: Size, step: u32) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path = std::env::temp_dir()
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let mut free = 0;
    let mut needed = 0;
    let mut divisor = 1;
    while divisor < step {
        needed += u64::from(size.0.div_ceil(divisor)) * u64::from(size.1.div_ceil(divisor)) * 4;
        divisor *= 2;
    }
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0
    {
        ensure!(
            free >= needed,
            "临时目录空间不足，PNG 分块缓存最多需要 {} MiB。请释放空间后重试。",
            needed.div_ceil(MIB)
        );
    }
    Ok(())
}

pub(super) fn png(input: BufReader<File>, progress: Option<&Progress>) -> Result<Option<Prepared>> {
    use png::{ColorType, Transformations};
    let mut decoder = png::Decoder::new(input);
    decoder.set_transformations(Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let info = reader.info();
    let size = info.size();
    if info.animation_control.is_some() || info.interlaced {
        return Ok(None);
    }
    let Some(step) = overview(size)? else {
        return Ok(None);
    };
    check_space(size, step)?;
    let transform = info
        .exif_metadata
        .as_deref()
        .and_then(Orientation::from_exif_chunk)
        .map(Transform::from_exif)
        .unwrap_or_default();
    let kind = reader.output_color_type().0;
    let opaque = matches!(kind, ColorType::Grayscale | ColorType::Rgb);
    let mut levels = Vec::new();
    let (mut w, mut h) = size;
    for i in 0..=step.trailing_zeros() {
        let last = i == step.trailing_zeros();
        levels.push(Level::new((w, h), last)?);
        if !last {
            w = w.div_ceil(2);
            h = h.div_ceil(2);
        }
    }
    let mut row = vec![0; size.0 as usize * 4];
    let mut tick = Instant::now();
    // A single queued strip bounds backpressure while inflating the next
    // one overlaps color conversion, reduction and file I/O.
    std::thread::scope(|scope| -> Result<()> {
        let (send, recv) = std::sync::mpsc::sync_channel(1);
        let producer = scope.spawn(move || -> Result<()> {
            let stride = reader.output_line_size(size.0).context("PNG 行宽过大。")?;
            for y in (0..size.1).step_by(STRIP as usize) {
                let count = STRIP.min(size.1 - y);
                let mut bytes = Vec::with_capacity(stride * count as usize);
                let mut runs = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    let line = reader.next_row()?.context("PNG 未读取完整。")?;
                    let data = line.data();
                    if !runs.is_empty() && data == &bytes[bytes.len() - stride..] {
                        *runs.last_mut().unwrap() += 1;
                    } else {
                        runs.push(1u32);
                        bytes.extend_from_slice(data);
                    }
                }
                if send.send((bytes, runs, stride)).is_err() {
                    return Ok(());
                }
            }
            reader.finish()?;
            Ok(())
        });
        for (bytes, runs, stride) in recv {
            for (data, repeat) in bytes.chunks_exact(stride).zip(runs) {
                let target = row.as_chunks_mut::<4>().0;
                match kind {
                    ColorType::Rgb => {
                        for (d, &[r, g, b]) in target.iter_mut().zip(data.as_chunks::<3>().0) {
                            *d = [b, g, r, 255];
                        }
                    }
                    ColorType::Rgba => {
                        for (d, &[r, g, b, a]) in target.iter_mut().zip(data.as_chunks::<4>().0) {
                            *d = [b, g, r, a];
                        }
                    }
                    ColorType::Grayscale => {
                        for (d, &v) in target.iter_mut().zip(data) {
                            *d = [v, v, v, 255];
                        }
                    }
                    ColorType::GrayscaleAlpha => {
                        for (d, &[v, a]) in target.iter_mut().zip(data.as_chunks::<2>().0) {
                            *d = [v, v, v, a];
                        }
                    }
                    ColorType::Indexed => bail!("无法展开 PNG 调色板。"),
                }
                for _ in 0..repeat {
                    Level::push(&mut levels, &row, opaque)
                        .context("无法写入大图临时缓存，请检查临时目录可用空间。")?;
                }
            }
            if let Some(tx) = progress {
                ensure!(!tx.is_closed(), "图片打开已取消。");
                if tick.elapsed() > Duration::from_millis(160) && !tx.is_full() {
                    let mut partial = RgbaImage::new(w, h);
                    let ready = &levels.last().unwrap().strip;
                    partial.as_mut()[..ready.len()].copy_from_slice(ready);
                    let (width, height) = transform.size(size);
                    let _ = tx.try_send(Picture {
                        image: surface(transform.apply(partial)),
                        width,
                        height,
                        tiles: None,
                        turns: 0,
                    });
                    tick = Instant::now();
                }
            }
        }
        producer
            .join()
            .map_err(|_| anyhow::anyhow!("PNG 解码器异常。"))?
    })?;
    let preview =
        RgbaImage::from_raw(w, h, levels.pop().unwrap().strip).context("PNG 预览尺寸不符。")?;
    for level in &mut levels {
        level.strip = Vec::new();
        level.half = Vec::new();
    }
    Ok(Some(Prepared {
        size,
        step,
        transform,
        preview,
        store: Storage::Rows(Bands { levels }),
    }))
}
