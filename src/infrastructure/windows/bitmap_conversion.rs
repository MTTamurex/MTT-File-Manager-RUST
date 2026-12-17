//! Bitmap and icon conversion functions
//! Follows .cursorrules: single responsibility, < 300 lines

use std::ffi::c_void;
use windows::{Win32::Graphics::Gdi::*, Win32::UI::WindowsAndMessaging::*};

/// Converts HBITMAP to RGBA buffer.
///
/// # Safety
/// Uses GetObjectW, GetDIBits. Does NOT delete the HBITMAP (caller's responsibility).
pub fn hbitmap_to_rgba(
    hbitmap: HBITMAP,
) -> std::result::Result<(Vec<u8>, u32, u32), Box<dyn std::error::Error>> {
    unsafe {
        let mut bm = BITMAP::default();
        GetObjectW(
            hbitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut _),
        );

        let width = bm.bmWidth as usize;
        let height = bm.bmHeight.unsigned_abs() as usize;

        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return Err("Invalid bitmap dimensions".into());
        }

        let mut buffer = vec![0u8; width * height * 4];

        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let hdc = GetDC(None);
        GetDIBits(
            hdc,
            hbitmap,
            0,
            height as u32,
            Some(buffer.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, hdc);

        // BGRA → RGBA conversion
        for pixel in buffer.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }

        // Legacy GDI bitmaps (24-bpp DIBs, monochrome check-mark bitmaps) carry
        // no alpha channel; GetDIBits leaves those bytes zeroed, which egui
        // renders as a fully transparent texture. Promote to opaque when no
        // pixel carries any alpha at all.
        if buffer.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
            for pixel in buffer.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
        }

        Ok((buffer, width as u32, height as u32))
    }
}

/// Converts HICON to RGBA buffer.
///
/// Similar to hbitmap_to_rgba but works with icons (which have masks).
///
/// # Safety
/// Uses GetIconInfo, GetDIBits. Does NOT free the HICON (caller's responsibility).
/// Windows GDI returns Pre-Multiplied Alpha.
pub fn hicon_to_rgba(
    hicon: HICON,
) -> std::result::Result<(Vec<u8>, u32, u32), Box<dyn std::error::Error>> {
    unsafe {
        let mut icon_info = ICONINFO::default();
        if GetIconInfo(hicon, &mut icon_info).is_err() {
            return Err("GetIconInfo failed".into());
        }

        let source_bitmap = if !icon_info.hbmColor.is_invalid() {
            icon_info.hbmColor
        } else {
            icon_info.hbmMask
        };

        let mut bm = BITMAP::default();
        GetObjectW(
            source_bitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut _),
        );

        let width = bm.bmWidth as usize;
        let mut height = bm.bmHeight.unsigned_abs() as usize;
        if icon_info.hbmColor.is_invalid() {
            height /= 2;
        }

        // Validate size (icons are usually small, but be defensive)
        if width == 0 || height == 0 || width > 256 || height > 256 {
            if !icon_info.hbmColor.is_invalid() {
                let _ = DeleteObject(icon_info.hbmColor.into());
            }
            let _ = DeleteObject(icon_info.hbmMask.into());
            return Err("Icon too large".into());
        }

        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            ReleaseDC(None, screen_dc);
            if !icon_info.hbmColor.is_invalid() {
                let _ = DeleteObject(icon_info.hbmColor.into());
            }
            let _ = DeleteObject(icon_info.hbmMask.into());
            return Err("CreateCompatibleDC failed".into());
        }

        let mut dib_bits: *mut c_void = std::ptr::null_mut();
        let dib =
            match CreateDIBSection(Some(screen_dc), &bi, DIB_RGB_COLORS, &mut dib_bits, None, 0) {
                Ok(dib) => dib,
                Err(error) => {
                    let _ = DeleteDC(mem_dc);
                    ReleaseDC(None, screen_dc);
                    if !icon_info.hbmColor.is_invalid() {
                        let _ = DeleteObject(icon_info.hbmColor.into());
                    }
                    let _ = DeleteObject(icon_info.hbmMask.into());
                    return Err(error.into());
                }
            };

        if dib.is_invalid() || dib_bits.is_null() {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            if !icon_info.hbmColor.is_invalid() {
                let _ = DeleteObject(icon_info.hbmColor.into());
            }
            let _ = DeleteObject(icon_info.hbmMask.into());
            return Err("CreateDIBSection failed".into());
        }

        let previous_bitmap = SelectObject(mem_dc, dib.into());
        std::ptr::write_bytes(dib_bits, 0, width * height * 4);

        let draw_result = DrawIconEx(
            mem_dc,
            0,
            0,
            hicon,
            width as i32,
            height as i32,
            0,
            Some(HBRUSH::default()),
            DI_NORMAL,
        );

        let mut buffer =
            std::slice::from_raw_parts(dib_bits as *const u8, width * height * 4).to_vec();
        if draw_result.is_ok() && has_no_alpha(&buffer) {
            apply_mask_alpha(screen_dc, icon_info.hbmMask, &mut buffer, width, height);
        }

        let _ = SelectObject(mem_dc, previous_bitmap);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);

        if !icon_info.hbmColor.is_invalid() {
            let _ = DeleteObject(icon_info.hbmColor.into());
        }
        let _ = DeleteObject(icon_info.hbmMask.into());

        if draw_result.is_err() {
            return Err("DrawIconEx failed".into());
        }

        // BGRA → RGBA conversion
        for pixel in buffer.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }

        Ok((buffer, width as u32, height as u32))
    }
}

fn has_no_alpha(buffer: &[u8]) -> bool {
    buffer.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0)
}

/// Legacy icons (4/8/24-bit, no alpha channel) draw with every alpha byte at
/// zero, which egui shows as a fully transparent texture. Their transparency
/// lives in the AND mask instead: a set bit is transparent, a clear bit opaque.
/// For monochrome icons the mask is twice as tall; its top half is the AND mask.
///
/// # Safety
/// `mask` must be a live bitmap; it is only read.
unsafe fn apply_mask_alpha(dc: HDC, mask: HBITMAP, buffer: &mut [u8], width: usize, height: usize) {
    let mut mask_info = BITMAP::default();
    GetObjectW(
        mask.into(),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut mask_info as *mut _ as *mut _),
    );
    let mask_height = mask_info.bmHeight.unsigned_abs() as usize;
    if mask_info.bmWidth as usize != width || mask_height < height {
        return;
    }

    let mut mask_pixels = vec![0u8; width * mask_height * 4];
    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(mask_height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let lines = GetDIBits(
        dc,
        mask,
        0,
        mask_height as u32,
        Some(mask_pixels.as_mut_ptr() as *mut _),
        &mut bi,
        DIB_RGB_COLORS,
    );
    if lines as usize != mask_height {
        return;
    }

    let and_mask = &mask_pixels[..width * height * 4];
    for (pixel, mask_pixel) in buffer
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(and_mask.as_chunks::<4>().0)
    {
        pixel[3] = if mask_pixel[0] == 0 { 255 } else { 0 };
    }
}

/// Creates a gray gradient placeholder for failed thumbnail extraction.
pub fn create_error_placeholder() -> (Vec<u8>, u32, u32) {
    let size = 256;
    let mut buffer = vec![0u8; size * size * 4];

    for (i, pixel) in buffer.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = i % size;
        let y = i / size;
        let intensity = ((x + y) as f32 / (size * 2) as f32 * 100.0) as u8 + 100;
        pixel[0] = intensity;
        pixel[1] = intensity;
        pixel[2] = intensity;
        pixel[3] = 255;
    }

    (buffer, 256, 256)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16×16 icon with no alpha channel whose left half is masked out.
    fn legacy_icon() -> HICON {
        const SIZE: i32 = 16;
        // 1 bpp rows are WORD-aligned: 2 bytes per 16-pixel row.
        let mask_bits: Vec<u8> = (0..SIZE).flat_map(|_| [0xFF, 0x00]).collect();
        unsafe {
            let screen_dc = GetDC(None);
            let color = CreateCompatibleBitmap(screen_dc, SIZE, SIZE);
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            let previous = SelectObject(mem_dc, color.into());
            let brush = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x0000_80FF));
            let rect = windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: SIZE,
                bottom: SIZE,
            };
            FillRect(mem_dc, &rect, brush);
            // Masked pixels must be black in the XOR image to stay transparent.
            let black = CreateSolidBrush(windows::Win32::Foundation::COLORREF(0));
            let left = windows::Win32::Foundation::RECT {
                right: SIZE / 2,
                ..rect
            };
            FillRect(mem_dc, &left, black);
            SelectObject(mem_dc, previous);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            let _ = DeleteObject(brush.into());
            let _ = DeleteObject(black.into());

            let mask = CreateBitmap(SIZE, SIZE, 1, 1, Some(mask_bits.as_ptr() as *const _));
            let info = ICONINFO {
                fIcon: true.into(),
                hbmMask: mask,
                hbmColor: color,
                ..Default::default()
            };
            let icon = CreateIconIndirect(&info).expect("legacy icon");
            let _ = DeleteObject(color.into());
            let _ = DeleteObject(mask.into());
            icon
        }
    }

    #[test]
    fn legacy_icons_take_their_transparency_from_the_and_mask() {
        let icon = legacy_icon();
        let result = hicon_to_rgba(icon);
        unsafe {
            let _ = DestroyIcon(icon);
        }
        let (pixels, width, height) = result.expect("conversion");
        assert_eq!((width, height), (16, 16));
        for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let x = index % 16;
            let expected = if x < 8 { 0 } else { 255 };
            assert_eq!(pixel[3], expected, "pixel {index}");
        }
    }
}
