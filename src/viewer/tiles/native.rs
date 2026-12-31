//! WIC source, scalers and (when supported) JPEG index live on one MTA thread.
use super::*;
use std::{collections::HashMap, os::windows::ffi::OsStrExt};
use windows::{
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::Imaging::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
            StructuredStorage::{PROPVARIANT, PropVariantClear, PropVariantToUInt16},
        },
    },
    core::{Interface, PCWSTR, w},
};

pub(super) struct Apartment;
impl Apartment {
    pub fn enter() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub(super) struct Codec {
    factory: IWICImagingFactory,
    frame: IWICBitmapFrameDecode,
    size: Size,
    levels: HashMap<u32, IWICBitmapSource>,
    jpeg: Option<IWICBitmapSourceTransform>,
}

fn orientation(frame: &IWICBitmapFrameDecode) -> Option<Orientation> {
    unsafe {
        let reader = frame.GetMetadataQueryReader().ok()?;
        for query in [w!("/app1/ifd/{ushort=274}"), w!("/ifd/{ushort=274}")] {
            let mut v = PROPVARIANT::default();
            let found = reader.GetMetadataByName(query, &mut v).is_ok();
            let value = PropVariantToUInt16(&v).ok();
            let _ = PropVariantClear(&mut v);
            if found {
                return Orientation::from_exif(value?.try_into().ok()?);
            }
        }
        None
    }
}

impl Codec {
    pub(super) fn read(&mut self, step: u32, r: Region) -> Result<RgbaImage> {
        // Scale at the decoder before converting to BGRA, preserving the
        // JPEG decoder's reduced-size IDCT and its random-access index.
        unsafe {
            if let Some(transform) = &self.jpeg {
                let output = (self.size.0.div_ceil(step), self.size.1.div_ceil(step));
                let (mut width, mut height) = output;
                let mut format = GUID_WICPixelFormat32bppBGRA;
                if transform.GetClosestSize(&mut width, &mut height).is_ok()
                    && output == (width, height)
                    && transform.GetClosestPixelFormat(&mut format).is_ok()
                    && (format == GUID_WICPixelFormat32bppBGRA
                        || format == GUID_WICPixelFormat24bppBGR)
                {
                    let region = WICRect {
                        X: r.x as i32,
                        Y: r.y as i32,
                        Width: r.w as i32,
                        Height: r.h as i32,
                    };
                    let channels = if format == GUID_WICPixelFormat32bppBGRA {
                        4
                    } else {
                        3
                    };
                    let mut data = vec![0; (r.w * r.h * channels) as usize];
                    if transform
                        .CopyPixels(
                            &region,
                            width,
                            height,
                            &format,
                            WICBitmapTransformRotate0,
                            r.w * channels,
                            &mut data,
                        )
                        .is_ok()
                    {
                        if channels == 4 {
                            return Ok(RgbaImage::from_raw(r.w, r.h, data).unwrap());
                        }
                        let mut pixels = RgbaImage::new(r.w, r.h);
                        for (pixel, &[b, g, r]) in pixels.pixels_mut().zip(data.as_chunks::<3>().0)
                        {
                            pixel.0 = [b, g, r, 255];
                        }
                        return Ok(pixels);
                    }
                }
            }
            if let std::collections::hash_map::Entry::Vacant(e) = self.levels.entry(step) {
                let fmt = &GUID_WICPixelFormat32bppBGRA;
                let source = if step == 1 {
                    WICConvertBitmapSource(fmt, &self.frame)?
                } else {
                    let scaler = self.factory.CreateBitmapScaler()?;
                    scaler.Initialize(
                        &self.frame,
                        self.size.0.div_ceil(step),
                        self.size.1.div_ceil(step),
                        WICBitmapInterpolationModeFant,
                    )?;
                    WICConvertBitmapSource(fmt, &scaler)?
                };
                e.insert(source);
            }
            let rect = WICRect {
                X: r.x as i32,
                Y: r.y as i32,
                Width: r.w as i32,
                Height: r.h as i32,
            };
            let mut pixels = RgbaImage::new(r.w, r.h);
            self.levels[&step].CopyPixels(&rect, r.w * 4, pixels.as_mut())?;
            Ok(pixels)
        }
    }
}

pub(super) fn open(path: &Path, format: ImageFormat) -> Result<Option<Prepared>> {
    let name = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let Ok(decoder) = factory.CreateDecoderFromFilename(
            PCWSTR(name.as_ptr()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        ) else {
            return Ok(None);
        };
        let Ok(frame) = decoder.GetFrame(0) else {
            return Ok(None);
        };
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let Some(step) = overview((w, h))? else {
            return Ok(None);
        };
        let transform = orientation(&frame)
            .map(Transform::from_exif)
            .unwrap_or_default();
        if format == ImageFormat::Jpeg
            && let Ok(jpeg) = frame.cast::<IWICJpegFrameDecode>()
            && jpeg.DoesSupportIndexing().is_ok_and(|v| v.as_bool())
        {
            jpeg.SetIndexing(WICJpegIndexingOptionsGenerateOnDemand, EDGE)?;
        }
        let jpeg = if format == ImageFormat::Jpeg {
            frame.cast().ok()
        } else {
            None
        };
        let mut codec = Codec {
            factory,
            frame,
            size: (w, h),
            levels: HashMap::new(),
            jpeg,
        };
        let preview = codec.read(
            step,
            Region {
                x: 0,
                y: 0,
                w: w.div_ceil(step),
                h: h.div_ceil(step),
            },
        )?;
        Ok(Some(Prepared {
            size: (w, h),
            step,
            transform,
            preview,
            store: Storage::Native(codec),
        }))
    }
}
