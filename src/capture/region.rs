//! Convert explicit Win32 window regions to physical desktop rectangles.
use super::{HWND, RECT, Rect, rect};
use std::mem::size_of;
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::GetWindowRect};

// Bound the work involved in subtracting a window with an arbitrary custom shape.
// GetRegionData fails if the buffer cannot contain the complete region.
#[repr(C)]
struct Bands {
    header: RGNDATAHEADER,
    rects: [RECT; 512],
}

fn bands(hwnd: HWND, origin: RECT, frame: Rect) -> Option<Vec<Rect>> {
    let mut data = Bands {
        header: RGNDATAHEADER::default(),
        rects: [RECT::default(); 512],
    };
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return None;
        }
        let read = GetWindowRgn(hwnd, region) == COMPLEXREGION
            && OffsetRgn(region, origin.left, origin.top) != RGN_ERROR
            && GetRegionData(region, size_of::<Bands>() as u32, (&raw mut data).cast()) != 0;
        DeleteObject(region);
        if !read {
            return None;
        }
    }
    Some(
        data.rects
            .get(..data.header.nCount as usize)?
            .iter()
            .filter_map(|&band| frame.intersection(rect(band)))
            .collect(),
    )
}

/// Bounds, optional shape, and whether the result can safely occlude a lower window.
pub(super) fn visible(hwnd: HWND, frame: Rect) -> Option<(Rect, Vec<Rect>, bool)> {
    let mut bounds = RECT::default();
    let kind = unsafe { GetWindowRgnBox(hwnd, &mut bounds) };
    match kind {
        NULLREGION => return None,
        SIMPLEREGION | COMPLEXREGION => {}
        // Ordinary windows have no explicit region.
        _ => return Some((frame, vec![], true)),
    }
    let mut origin = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut origin) } == 0 {
        return Some((frame, vec![], false));
    }
    let clip = frame.intersection(Rect::new(
        origin.left.saturating_add(bounds.left),
        origin.top.saturating_add(bounds.top),
        origin.left.saturating_add(bounds.right),
        origin.top.saturating_add(bounds.bottom),
    ))?;
    if kind == SIMPLEREGION {
        return Some((clip, vec![], true));
    }
    match bands(hwnd, origin, clip) {
        Some(parts) if parts.is_empty() => None,
        Some(parts) => Some((clip, parts, true)),
        // Unresolved shapes still need masking, but cannot punch a hole in a mask.
        None => Some((clip, vec![], false)),
    }
}
