//! The tray popup is a GDI window. Give DWM a premultiplied 32-bit bitmap
//! while preserving the existing text, icons and selection rendering.
use super::super::{graphics::Bitmap, session_exit};
use super::{layout, paint, Layout, State};
use crate::infrastructure::windows::window_effects;
use crate::ui::theme::{
    self,
    effects::{PopupBackground, TrayImage},
};
use eframe::egui::Color32;
use std::cell::RefCell;
use std::ptr::NonNull;
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Gdi::*;

pub(super) struct Backdrop {
    dc: HDC,
    bitmap: Bitmap,
    pixels: NonNull<u32>,
    stride: usize,
    height: usize,
    background: PopupBackground,
    image: Option<RefCell<TrayImage>>,
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        // Release the selection before the owned bitmap is dropped.
        unsafe {
            let _ = DeleteDC(self.dc);
        }
    }
}

impl Backdrop {
    pub(super) fn new(hwnd: HWND, layout: &Layout) -> Option<Self> {
        let ctx = session_exit::context()?;
        let effect = theme::effects::root(&ctx);
        if !effect.active() || !window_effects::allowed() {
            return None;
        }
        let style = ctx.global_style();
        let background =
            PopupBackground::for_tray(style.visuals.window_fill, effect, theme::accent_color(&ctx));
        // Allocate before enabling alpha so a failed allocation stays opaque.
        let mut surface = Self::allocate(layout, background)?;
        if theme::effects::image_status(&ctx).is_some() {
            surface.image = Some(RefCell::new(theme::effects::tray_image(&ctx)?));
        } else {
            window_effects::apply_popup(hwnd, effect.kind, style.visuals.dark_mode).ok()?;
        }
        Some(surface)
    }

    fn allocate(layout: &Layout, background: PopupBackground) -> Option<Self> {
        // The menu can expand while open. A DPI change dismisses it.
        let width = layout.px(layout::WIDTH);
        let height = layout.px(layout::MAX_HEIGHT);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: the bitmap owns the top-down pixels until after DeleteDC.
        unsafe {
            let bitmap =
                Bitmap(CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?);
            let pixels = NonNull::new(bits.cast())?;
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let surface = Self {
                dc,
                bitmap,
                pixels,
                stride: width as usize,
                height: height as usize,
                background,
                image: None,
            };
            if SelectObject(dc, surface.bitmap.0.into()).is_invalid() {
                return None;
            }
            Some(surface)
        }
    }

    pub(super) fn draw(&self, target: HDC, state: &State) {
        let bounds = state.layout.bounds;
        let width = ((bounds.right - bounds.left) as usize).min(self.stride);
        let height = ((bounds.bottom - bounds.top) as usize).min(self.height);
        let mut image = self.image.as_ref().map(RefCell::borrow_mut);
        let image = image.as_mut().map(|image| image.pixels(width, height));
        paint::paint(self.dc, state);
        // SAFETY: the UI thread owns the DIB. Finish GDI writes before accessing
        // its pixels, and end the slice borrow before submitting the blit.
        unsafe {
            let _ = GdiFlush();
            let pixels = std::slice::from_raw_parts_mut(self.pixels.as_ptr(), self.stride * height);
            let rows = pixels.chunks_exact_mut(self.stride);
            for (y, row) in rows.enumerate() {
                let fill = self.background.color_at(y as f32 / height as f32);
                let underlay = image.map(|pixels| &pixels[y * width..(y + 1) * width]);
                composite(
                    &mut row[..width],
                    state.resources.colors.background,
                    fill,
                    underlay,
                );
            }
            let _ = BitBlt(
                target,
                0,
                0,
                width as i32,
                height as i32,
                Some(self.dc),
                0,
                0,
                SRCCOPY,
            );
        }
    }
}

fn composite(row: &mut [u32], background: COLORREF, fill: Color32, image: Option<&[Color32]>) {
    let [r, g, b, _] = background.0.to_le_bytes();
    let surface = u32::from_le_bytes([b, g, r, 0]);
    let bgra = |c: Color32| u32::from_le_bytes([c.b(), c.g(), c.r(), c.a()]);
    let tint = bgra(fill);
    // GDI leaves alpha undefined. Restore full opacity on every foreground pixel.
    for (x, pixel) in row.iter_mut().enumerate() {
        *pixel = if *pixel & 0x00ff_ffff == surface {
            image.map_or(tint, |pixels| bgra(pixels[x].blend(fill)))
        } else {
            *pixel | 0xff00_0000
        };
    }
}

#[cfg(test)]
mod tests;
