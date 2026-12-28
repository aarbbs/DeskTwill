//! One-shot public Windows.Graphics.Capture surfaces. No resident capture session.
//! A window or monitor can change size during startup. Never stretch it to fit.
use super::{Bitmap, Rect, Scene, affinity};
use anyhow::{Context, Result, ensure};
use std::{sync::mpsc, time::Duration};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIDevice},
            Gdi::HMONITOR,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
            RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
        },
    },
    core::{Interface, factory},
};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect},
};

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}
struct Device {
    factory: IGraphicsCaptureItemInterop,
    d3d: ID3D11Device,
    context: ID3D11DeviceContext,
    device: IDirect3DDevice,
    _runtime: Runtime, // release COM objects first
}
impl Device {
    fn new() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        let runtime = Runtime;
        ensure!(GraphicsCaptureSession::IsSupported()?, "系统不支持合成截图");
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let d3d = device.context("无法创建图形设备")?;
        let dxgi: IDXGIDevice = d3d.cast()?;
        Ok(Self {
            factory: factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?,
            d3d,
            context: context.context("无法创建图形上下文")?,
            device: unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?,
            _runtime: runtime,
        })
    }

    fn grab(&self, item: GraphicsCaptureItem, bounds: Rect, area: Rect) -> Result<Bitmap> {
        let size = item.Size()?;
        ensure!(
            bounds.intersection(area) == Some(area)
                && size.Width == bounds.width()
                && size.Height == bounds.height(),
            "窗口大小已变化"
        );
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &self.device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            1,
            size,
        )?;
        let result = (|| {
            let (tx, rx) = mpsc::sync_channel(1);
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                let _ = tx.try_send(());
                Ok(())
            }))?;
            let session = pool.CreateCaptureSession(&item)?;
            let result = (|| {
                session.SetIsCursorCaptureEnabled(false)?;
                session.StartCapture()?;
                rx.recv_timeout(Duration::from_millis(650))
                    .context("等待合成画面超时")?;
                let frame = pool.TryGetNextFrame()?;
                let image = self.read(&frame, bounds, area);
                let _ = frame.Close();
                image
            })();
            let _ = session.Close();
            result
        })();
        let _ = pool.Close();
        result
    }

    fn read(&self, frame: &Direct3D11CaptureFrame, bounds: Rect, area: Rect) -> Result<Bitmap> {
        let size = frame.ContentSize()?;
        ensure!(
            size.Width == bounds.width() && size.Height == bounds.height(),
            "合成帧大小已变化"
        );
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        ensure!(
            desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM
                && desc.SampleDesc.Count == 1
                && desc.Width >= size.Width as u32
                && desc.Height >= size.Height as u32,
            "合成帧格式不匹配"
        );
        let (width, height) = (area.width() as u32, area.height() as u32);
        let staging = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: desc.Format,
            SampleDesc: desc.SampleDesc,
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let region = D3D11_BOX {
            left: (area.x - bounds.x) as u32,
            top: (area.y - bounds.y) as u32,
            right: (area.right - bounds.x) as u32,
            bottom: (area.bottom - bounds.y) as u32,
            front: 0,
            back: 1,
        };
        let stride = width as usize * 4;
        let mut bytes = vec![0; stride * height as usize];
        unsafe {
            let mut copy = None;
            self.d3d.CreateTexture2D(&staging, None, Some(&mut copy))?;
            let copy = copy.context("无法分配合成画面")?;
            self.context
                .CopySubresourceRegion(&copy, 0, 0, 0, 0, &texture, 0, Some(&region));
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let valid = !mapped.pData.is_null() && mapped.RowPitch as usize >= stride;
            if valid {
                for (y, row) in bytes.chunks_exact_mut(stride).enumerate() {
                    // D3D may align rows. Read only valid BGRA bytes while mapped.
                    let start = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize);
                    row.copy_from_slice(std::slice::from_raw_parts(start, stride));
                }
            }
            self.context.Unmap(&copy, 0);
            ensure!(valid, "合成数据不可用");
        }
        Ok(Bitmap {
            width,
            height,
            bytes,
        })
    }
}

pub(super) fn window(handle: usize, bounds: Rect, area: Rect) -> Result<Bitmap> {
    let hwnd = HWND(handle as _);
    ensure!(affinity(hwnd.0) == Some(false), "窗口未允许捕获");
    let device = Device::new()?;
    let item = unsafe { device.factory.CreateForWindow(hwnd)? };
    let image = device.grab(item, bounds, area)?;
    // Transparent corners would require the background. Use monitor composition instead.
    ensure!(
        affinity(hwnd.0) == Some(false) && image.bytes.iter().skip(3).step_by(4).all(|&a| a == 255),
        "窗口包含透明区域或状态已变化"
    );
    Ok(image)
}

pub(super) fn desktop(scene: &Scene, area: Rect) -> Result<Bitmap> {
    let device = Device::new()?;
    let mut output = Bitmap {
        width: area.width() as u32,
        height: area.height() as u32,
        bytes: vec![0; area.width() as usize * area.height() as usize * 4],
    };
    let mut copied = false;
    for &bounds in &scene.monitors {
        let Some(part) = area.intersection(bounds) else {
            continue;
        };
        if scene.covered(part) {
            continue;
        }
        let rect = RECT {
            left: bounds.x,
            top: bounds.y,
            right: bounds.right,
            bottom: bounds.bottom,
        };
        let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) };
        ensure!(!monitor.is_null(), "显示器已断开");
        let item = unsafe { device.factory.CreateForMonitor(HMONITOR(monitor))? };
        let pixels = device.grab(item, bounds, part)?;
        output.blit(area, &pixels, part, part)?;
        copied = true;
    }
    ensure!(copied, "所选范围没有可用画面");
    for a in output.bytes.iter_mut().skip(3).step_by(4) {
        *a = 255;
    }
    Ok(output)
}
