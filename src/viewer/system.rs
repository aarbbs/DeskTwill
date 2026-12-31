//! Windows codecs understand HEIF primary images, tile grids and orientation.
//! The stream contains only the bytes of the file the user opened.
use super::*;
use windows::{
    Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
        ExifOrientationMode,
    },
    Security::Cryptography::CryptographicBuffer,
    Storage::Streams::InMemoryRandomAccessStream,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

pub fn decoder_extensions() -> Result<Vec<String>> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
    let _runtime = Runtime;
    let mut extensions = Vec::new();
    for codec in BitmapDecoder::GetDecoderInformationEnumerator()? {
        for ext in codec.FileExtensions()? {
            extensions.push(
                ext.to_string_lossy()
                    .trim_start_matches('.')
                    .to_ascii_lowercase(),
            );
        }
    }
    Ok(extensions)
}

pub(super) fn decode(bytes: &[u8]) -> Result<Vec<Frame>> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
    let _runtime = Runtime;
    let stream = InMemoryRandomAccessStream::new()?;
    let written = stream
        .WriteAsync(&CryptographicBuffer::CreateFromByteArray(bytes)?)?
        .join()?;
    ensure!(written as usize == bytes.len(), "未能读取完整图片。");
    stream.Seek(0)?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let (w, h) = (
        decoder.OrientedPixelWidth()?,
        decoder.OrientedPixelHeight()?,
    );
    dimensions((w, h))?;
    let data = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Rgba8,
            BitmapAlphaMode::Straight,
            &BitmapTransform::new()?,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )?
        .join()?;
    let pixels = data.DetachPixelData()?;
    ensure!(
        pixels.len() == w as usize * h as usize * 4,
        "系统解码结果尺寸不符。"
    );
    let image =
        image::RgbaImage::from_raw(w, h, pixels.to_vec()).context("系统图片数据不完整。")?;
    Ok(vec![Frame::new(image)])
}

#[test]
fn system_decodes_real_pixels() -> Result<()> {
    assert!(decoder_extensions()?.iter().any(|e| e == "png"));
    let image = image::RgbaImage::from_pixel(24, 16, image::Rgba([9, 87, 202, 255]));
    let mut data = Cursor::new(Vec::new());
    image.write_to(&mut data, ImageFormat::Png)?;
    let frames = decode(&data.into_inner())?;
    assert_eq!(frames[0].buffer(), &image);
    Ok(())
}
