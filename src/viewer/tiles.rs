//! Static large images. The worker owns the codec and its apartment for the
//! lifetime of one picture. Requests are bounded; dropping the viewer closes it.
mod native;
mod scan;
#[cfg(test)]
mod tests;

use super::geometry::{Size, Transform};
use super::*;
use async_channel::{Receiver, Sender, bounded};
use image::{RgbaImage, metadata::Orientation};
use std::io::{BufReader, Seek};

// A one-pixel guard on each side keeps bilinear sampling across tile
// boundaries inside the source, while GPU textures stay at most 512².
pub const EDGE: u32 = 510;
pub const MAX_FILE: u64 = 1024 * MIB;
pub(super) const MAX_SIDE: u32 = 65535;
pub(super) const MAX_PIXELS: u64 = 768_000_000;
const DIRECT: u64 = 16_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub step: u32,
    pub x: u32,
    pub y: u32,
}

type Surface = Arc<gpui::RenderImage>;
pub type Progress = Sender<Picture>;

fn surface(pixels: RgbaImage) -> Surface {
    Arc::new(gpui::RenderImage::new(vec![Frame::new(pixels)]))
}

enum Request {
    Tiles {
        keys: Vec<Key>,
        turns: u8,
        reply: Sender<Result<Vec<(Key, Surface)>>>,
    },
    Crop {
        area: Region,
        turns: u8,
        reply: Sender<Result<RgbaImage>>,
    },
}

pub struct Source {
    pub step: u32,
    requests: Sender<Request>,
}

impl Source {
    // Export once at native resolution on the existing codec thread.
    pub(super) fn crop(&self, area: Region, turns: u8) -> Result<RgbaImage> {
        let (reply, rx) = bounded(1);
        self.requests
            .send_blocking(Request::Crop { area, turns, reply })
            .map_err(|_| anyhow::anyhow!("图片读取已停止。"))?;
        rx.recv_blocking().context("图片读取已停止。")?
    }

    pub async fn fetch(&self, keys: Vec<Key>, turns: u8) -> Result<Vec<(Key, Surface)>> {
        let (reply, rx) = bounded(1);
        self.requests
            .send(Request::Tiles { keys, turns, reply })
            .await
            .map_err(|_| anyhow::anyhow!("图片读取已停止。"))?;
        rx.recv().await.context("图片读取已停止。")?
    }
}

enum Storage {
    Native(native::Codec),
    Rows(scan::Bands),
}
struct Prepared {
    size: Size,
    step: u32,
    transform: Transform,
    preview: RgbaImage,
    store: Storage,
}

fn overview((w, h): Size) -> Result<Option<u32>> {
    let pixels = u64::from(w) * u64::from(h);
    ensure!(
        w > 0 && h > 0 && w.max(h) <= MAX_SIDE && pixels <= MAX_PIXELS,
        "图片 {w} × {h} 超限。大图单边最多 65535 像素，总计 7.68 亿像素。"
    );
    if pixels <= DIRECT && w.max(h) <= 8192 {
        return Ok(None);
    }
    let mut step = 2;
    while w.max(h).div_ceil(step) > 4096 || pixels > 3_200_000 * u64::from(step).pow(2) {
        step *= 2;
    }
    Ok(Some(step))
}

impl Prepared {
    fn region(&self, key: Key, turns: u8) -> Result<(Transform, Region)> {
        ensure!(
            key.step.is_power_of_two() && key.step < self.step,
            "无效的图层。"
        );
        let src = (
            self.size.0.div_ceil(key.step),
            self.size.1.div_ceil(key.step),
        );
        let trans = Transform {
            turns: (self.transform.turns + turns) % 4,
            ..self.transform
        };
        let (w, h) = trans.size(src);
        let (x, y) = (key.x * EDGE, key.y * EDGE);
        ensure!(x < w && y < h, "图块超出图片范围。");
        let rect = trans.inverse(
            Region {
                x: x.saturating_sub(1),
                y: y.saturating_sub(1),
                w: (x + EDGE + 1).min(w) - x.saturating_sub(1),
                h: (y + EDGE + 1).min(h) - y.saturating_sub(1),
            },
            src,
        );
        Ok((trans, rect))
    }

    fn crop(&mut self, area: Region, turns: u8) -> Result<RgbaImage> {
        let transform = Transform {
            turns: (self.transform.turns + turns) % 4,
            ..self.transform
        };
        let r = transform.inverse(area, self.size);
        let pixels = match &mut self.store {
            Storage::Native(codec) => codec.read(1, r)?,
            Storage::Rows(b) => b.read(1, r)?,
        };
        Ok(transform.apply(pixels))
    }

    fn batch(
        &mut self,
        keys: &[Key],
        turns: u8,
        reply: &Sender<Result<Vec<(Key, Surface)>>>,
    ) -> Result<Vec<(Key, Surface)>> {
        // Unindexed JPEGs may rescan all preceding scanlines on every crop.
        // Request adjacent visible tiles in one bounded decoder call.
        let step = keys.first().context("缺少图块")?.step;
        let parts = keys
            .iter()
            .map(|&key| {
                ensure!(key.step == step, "图块分辨率不一致。");
                let (transform, rect) = self.region(key, turns)?;
                Ok((key, transform, rect))
            })
            .collect::<Result<Vec<_>>>()?;
        let union = parts
            .iter()
            .map(|p| p.2)
            .reduce(|a, b| {
                let x = a.x.min(b.x);
                let y = a.y.min(b.y);
                Region {
                    x,
                    y,
                    w: (a.x + a.w).max(b.x + b.w) - x,
                    h: (a.y + a.h).max(b.y + b.h) - y,
                }
            })
            .unwrap();
        ensure!(
            union.w <= EDGE * 4 + 2 && union.h <= EDGE * 4 + 2,
            "图块请求范围过大。"
        );
        let group = match &mut self.store {
            Storage::Native(codec) => Some(codec.read(step, union)?),
            Storage::Rows(_) => None,
        };
        parts
            .into_iter()
            .map(|(k, transform, r)| {
                ensure!(!reply.is_closed(), "已取消。");
                let pixels = match (&mut self.store, &group) {
                    (Storage::Rows(b), _) => b.read(step, r)?,
                    (_, Some(buf)) => {
                        image::imageops::crop_imm(buf, r.x - union.x, r.y - union.y, r.w, r.h)
                            .to_image()
                    }
                    _ => unreachable!(),
                };
                Ok((k, surface(transform.apply(pixels))))
            })
            .collect()
    }
}

fn serve(mut image: Prepared, requests: Receiver<Request>) {
    while let Ok(job) = requests.recv_blocking() {
        match job {
            Request::Tiles { keys, turns, reply } if !reply.is_closed() => {
                let _ = reply.send_blocking(image.batch(&keys, turns, &reply));
            }
            Request::Crop { area, turns, reply } if !reply.is_closed() => {
                let _ = reply.send_blocking(image.crop(area, turns));
            }
            _ => {}
        }
    }
}

pub(super) fn try_open(path: &Path, progress: Option<Progress>) -> Result<Option<Picture>> {
    let mut input = BufReader::new(fs::File::open(path)?);
    let mut head = [0; 24];
    if input.read_exact(&mut head).is_err() {
        return Ok(None);
    }
    let Ok(format) = image::guess_format(&head) else {
        return Ok(None);
    };
    match format {
        ImageFormat::Png => {
            let w = u32::from_be_bytes(head[16..20].try_into().unwrap());
            let h = u32::from_be_bytes(head[20..24].try_into().unwrap());
            if overview((w, h))?.is_none() {
                return Ok(None);
            }
            input.rewind()?;
        }
        ImageFormat::Jpeg | ImageFormat::Tiff | ImageFormat::Bmp => {}
        _ => return Ok(None),
    }
    let path = path.to_owned();
    let (send, recv) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("picture-tiles".into())
        .spawn(move || {
            // COM objects must be released before uninitializing this thread.
            let mut apartment = None;
            let init = || -> Result<Option<Prepared>> {
                if format == ImageFormat::Png {
                    return scan::png(input, progress.as_ref());
                }
                apartment = Some(native::Apartment::enter()?);
                native::open(&path, format)
            };
            match init() {
                Ok(Some(mut image)) => {
                    let (tx, rx) = bounded(1);
                    let (width, height) = image.transform.size(image.size);
                    let preview = std::mem::take(&mut image.preview);
                    let picture = Picture {
                        width,
                        height,
                        image: surface(image.transform.apply(preview)),
                        tiles: Some(Arc::new(Source {
                            step: image.step,
                            requests: tx,
                        })),
                        turns: 0,
                    };
                    if send.send(Ok(Some(picture))).is_ok() {
                        serve(image, rx);
                    }
                }
                Ok(None) => {
                    let _ = send.send(Ok(None));
                }
                Err(e) => {
                    let _ = send.send(Err(e));
                }
            }
            drop(apartment);
        })?;
    recv.recv().context("大图读取线程提前结束。")?
}
