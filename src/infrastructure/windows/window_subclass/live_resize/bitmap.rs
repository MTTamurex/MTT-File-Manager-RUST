//! Opaque presentation for Vulkan while its Win32 surface still has the old
//! extent. The child sits below the native video, and only lives for the drag.

use eframe::egui_wgpu::winit::live_resize::Pixels;
use eframe::wgpu::TextureFormat;
use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDCEx,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DCX_CACHE, DIB_RGB_COLORS, HBITMAP, HDC,
    SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SetWindowPos, UpdateLayeredWindowIndirect, HWND_BOTTOM,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, ULW_OPAQUE, UPDATELAYEREDWINDOWINFO, WS_CHILD,
    WS_DISABLED, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_VISIBLE,
};

pub(super) struct Layer {
    window: Child,
    image: Image,
    pub(super) size: [u32; 2],
}

impl Layer {
    pub(super) fn prepare(owner: HWND, previous: Option<Self>, pixels: Pixels<'_>) -> Option<Self> {
        let Pixels {
            data,
            size,
            capacity,
            format,
        } = pixels;
        let [width, height] = size;
        let [pitch, rows] = capacity;
        if width == 0 || height == 0 || width > pitch || height > rows {
            return None;
        }
        let stride = (pitch as usize).checked_mul(4)?;
        if data.len() != stride.checked_mul(rows as usize)? {
            return None;
        }
        let (window, image) = match previous {
            Some(layer) if layer.image.capacity == capacity => (layer.window, layer.image),
            Some(layer) => (layer.window, Image::new(capacity)?),
            None => (Child::new(owner)?, Image::new(capacity)?),
        };
        // Align the last client pixel with the last pixel of the DIB. Both
        // images have the same row pitch so this needs just one copy, including
        // the padding between rows but excluding padding after the last one.
        let bytes = stride * (height - 1) as usize + width as usize * 4;
        // SAFETY: the bounds above ensure the source and destination ranges
        // fit in their separate allocations.
        let dst =
            unsafe { std::slice::from_raw_parts_mut(image.bits.add(data.len() - bytes), bytes) };
        let src = &data[..bytes];
        match format {
            TextureFormat::Bgra8Unorm => dst.copy_from_slice(src),
            TextureFormat::Rgba8Unorm => {
                for (pixel, &[r, g, b, a]) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(src.as_chunks::<4>().0)
                {
                    *pixel = [b, g, r, a];
                }
            }
            _ => return None,
        }
        Some(Self {
            window,
            image,
            size,
        })
    }

    fn offset(&self) -> POINT {
        POINT {
            x: (self.image.capacity[0] - self.size[0]) as i32,
            y: (self.image.capacity[1] - self.size[1]) as i32,
        }
    }

    pub(super) fn show(&self) -> bool {
        // Keep the bottom-right corner attached to the client. Moving the
        // child with its pixels makes DWM apply both geometry changes together.
        // A stationary child can show new pixels against the old border, while
        // reallocating the surface for each mouse event costs most of a frame.
        let offset = self.offset();
        let position = POINT {
            x: -offset.x,
            y: -offset.y,
        };
        let size = SIZE {
            cx: self.image.capacity[0] as i32,
            cy: self.image.capacity[1] as i32,
        };
        let dirty = RECT {
            left: offset.x,
            top: offset.y,
            right: size.cx,
            bottom: size.cy,
        };
        let origin = POINT::default();
        let update = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            pptDst: &position,
            psize: &size,
            hdcSrc: self.image.dc,
            pptSrc: &origin,
            dwFlags: ULW_OPAQUE,
            prcDirty: &dirty,
            ..Default::default()
        };
        // SAFETY: the DC, selected bitmap and all pointers outlive the copy.
        unsafe { UpdateLayeredWindowIndirect(self.window.0, &update) }.as_bool()
    }

    /// A copy-based Vulkan present can skip the area behind an opaque child.
    /// Seed the owner's redirection bitmap while the last frame still covers
    /// it. A normal GetDC would clip out the child and leave the old width.
    pub(super) fn seed_owner(&self, owner: HWND) {
        let [width, height] = self.size;
        let offset = self.offset();
        unsafe {
            let dc = GetDCEx(Some(owner), None, DCX_CACHE);
            if !dc.is_invalid() {
                let _ = BitBlt(
                    dc,
                    0,
                    0,
                    width as i32,
                    height as i32,
                    Some(self.image.dc),
                    offset.x,
                    offset.y,
                    SRCCOPY,
                );
                let _ = GdiFlush();
                ReleaseDC(Some(owner), dc);
            }
        }
    }
}

struct Child(HWND);

impl Child {
    fn new(owner: HWND) -> Option<Self> {
        // SAFETY: this is a non-interactive child of the current UI thread's
        // root. No pointers are retained by the standard window class.
        unsafe {
            let layer = Self(
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_LAYERED,
                    w!("static"),
                    w!(""),
                    WS_CHILD | WS_VISIBLE | WS_DISABLED,
                    0,
                    0,
                    0,
                    0,
                    Some(owner),
                    None,
                    None,
                    None,
                )
                .ok()?,
            );
            SetWindowPos(
                layer.0,
                Some(HWND_BOTTOM),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )
            .ok()?;
            Some(layer)
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

struct Image {
    capacity: [u32; 2],
    bits: *mut u8,
    dc: HDC,
    bitmap: HBITMAP,
}

impl Image {
    fn new([width, height]: [u32; 2]) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width.try_into().ok()?,
                biHeight: -i32::try_from(height).ok()?,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the DIB owns the bits for its entire lifetime. The private
        // DC releases the selection before the bitmap is deleted.
        unsafe {
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let dc = CreateCompatibleDC(None);
            let image = Self {
                capacity: [width, height],
                bits: bits.cast(),
                dc,
                bitmap,
            };
            if bits.is_null() || dc.is_invalid() || SelectObject(dc, bitmap.into()).is_invalid() {
                return None;
            }
            Some(image)
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        // Delete the private memory DC first to release its bitmap selection.
        unsafe {
            if !self.dc.is_invalid() {
                let _ = DeleteDC(self.dc);
            }
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

#[test]
fn padded_rows_keep_their_colors_at_the_bottom_right_of_the_bitmap() {
    use windows::Win32::Graphics::Gdi::GetPixel;

    let owner = super::tests::hidden_owner();
    for format in [TextureFormat::Rgba8Unorm, TextureFormat::Bgra8Unorm] {
        let mut data = [0; 4 * 4 * 3];
        let red = if format == TextureFormat::Rgba8Unorm {
            0
        } else {
            2
        };
        data[red] = 255;
        data[16 + 4 + 2 - red] = 255;
        let pixels = Pixels {
            data: &data,
            size: [2, 2],
            capacity: [4, 3],
            format,
        };
        let layer = Layer::prepare(owner, None, pixels).unwrap();
        let dc = layer.image.dc;
        unsafe {
            assert_eq!(GetPixel(dc, 2, 1).0, 0x0000ff);
            assert_eq!(GetPixel(dc, 3, 2).0, 0xff0000);
        }
    }
    unsafe { DestroyWindow(owner).unwrap() };
}
