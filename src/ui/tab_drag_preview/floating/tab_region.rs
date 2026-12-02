//! Clip the preview window to the tab's own rounded shape.
//!
//! Glow cannot rely on DWM alpha composition for the preview: depending on the
//! driver's OpenGL present path the transparent backbuffer reaches the screen
//! as black, with a stray frame line on top. A window region needs no alpha, so
//! everything outside the tab is simply not part of the window.
use eframe::egui;
use std::cell::Cell;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreatePolygonRgn, DeleteObject, SetWindowRgn, ALTERNATE,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

const ARC_SEGMENTS: usize = 6;

/// The tab in client coordinates, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TabShape {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    /// nw, ne, se, sw
    radii: [i32; 4],
}

impl TabShape {
    pub(super) fn new(tab: egui::Rect, corners: egui::CornerRadius, pixels_per_point: f32) -> Self {
        let px = |value: f32| (value * pixels_per_point).round() as i32;
        let (left, top, right, bottom) = (
            px(tab.left()),
            px(tab.top()),
            px(tab.right()),
            px(tab.bottom()),
        );
        let limit = (right - left).min(bottom - top).max(0) / 2;
        let radius = |value: u8| px(f32::from(value)).clamp(0, limit);
        Self {
            left,
            top,
            right,
            bottom,
            radii: [
                radius(corners.nw),
                radius(corners.ne),
                radius(corners.se),
                radius(corners.sw),
            ],
        }
    }

    /// Outline offset by `origin` (client origin inside the window rectangle).
    fn outline(self, origin: (i32, i32)) -> Vec<POINT> {
        let [nw, ne, se, sw] = self.radii;
        // Corner arc centers and the angle (in quarter turns) where each arc starts.
        let corners = [
            (self.left + nw, self.top + nw, nw, 2.0),
            (self.right - ne, self.top + ne, ne, 3.0),
            (self.right - se, self.bottom - se, se, 0.0),
            (self.left + sw, self.bottom - sw, sw, 1.0),
        ];
        let mut points = Vec::with_capacity(4 * (ARC_SEGMENTS + 1));
        for (cx, cy, radius, start) in corners {
            let steps = if radius == 0 { 0 } else { ARC_SEGMENTS };
            for step in 0..=steps {
                let angle =
                    (start + step as f32 / ARC_SEGMENTS as f32) * std::f32::consts::FRAC_PI_2;
                let r = radius as f32;
                points.push(POINT {
                    x: origin.0 + cx + (r * angle.cos()).round() as i32,
                    y: origin.1 + cy + (r * angle.sin()).round() as i32,
                });
            }
        }
        points
    }
}

/// Window handle, shape and client origin of the last region applied.
type AppliedRegion = (isize, TabShape, (i32, i32));

thread_local! {
    static APPLIED: Cell<Option<AppliedRegion>> = const { Cell::new(None) };
}

/// Apply `shape` to `hwnd` unless that exact region is already in place.
pub(super) fn apply(hwnd: HWND, shape: TabShape) {
    let origin = client_origin(hwnd);
    let key = (hwnd.0 as isize, shape, origin);
    if APPLIED.get() == Some(key) {
        return;
    }
    let points = shape.outline(origin);
    unsafe {
        let region = CreatePolygonRgn(&points, ALTERNATE);
        if region.is_invalid() {
            return;
        }
        if SetWindowRgn(hwnd, Some(region), true) != 0 {
            // Windows owns the region after a successful call.
            APPLIED.set(Some(key));
        } else {
            let _ = DeleteObject(region.into());
        }
    }
}

/// Client origin relative to the window rectangle, which window regions use.
fn client_origin(hwnd: HWND) -> (i32, i32) {
    let mut window = RECT::default();
    let mut client = POINT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut window).is_err() || !ClientToScreen(hwnd, &mut client).as_bool()
        {
            return (0, 0);
        }
    }
    (client.x - window.left, client.y - window.top)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, SIMPLEREGION};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};

    fn shape(corners: egui::CornerRadius, scale: f32) -> TabShape {
        let tab = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(120.0, 32.0));
        TabShape::new(tab, corners, scale)
    }

    #[test]
    fn shape_scales_with_dpi_and_keeps_the_transparent_padding_outside() {
        let scaled = shape(egui::CornerRadius::same(8), 1.5);
        assert_eq!(
            (scaled.left, scaled.top, scaled.right, scaled.bottom),
            (15, 15, 195, 63)
        );
        assert_eq!(scaled.radii, [12; 4]);
    }

    #[test]
    fn outline_stays_inside_the_tab_and_keeps_square_corners_square() {
        let square_bottom = egui::CornerRadius {
            nw: 8,
            ne: 8,
            sw: 0,
            se: 0,
        };
        let shape = shape(square_bottom, 1.0);
        let points = shape.outline((0, 0));
        assert!(points.iter().all(|p| (10..=130).contains(&p.x)));
        assert!(points.iter().all(|p| (10..=42).contains(&p.y)));
        assert!(points.contains(&POINT { x: 130, y: 42 }));
        assert!(points.contains(&POINT { x: 10, y: 42 }));
        assert!(!points.contains(&POINT { x: 10, y: 10 }));
    }

    #[test]
    fn radius_never_exceeds_half_the_tab() {
        let shape = shape(egui::CornerRadius::same(255), 2.0);
        assert_eq!(shape.radii, [32; 4]);
    }

    #[test]
    fn region_is_applied_to_the_window_in_window_coordinates() {
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("tab region test"),
                WS_POPUP,
                0,
                0,
                140,
                52,
                None,
                None,
                None,
                None,
            )
        }
        .expect("hidden test window");
        apply(hwnd, shape(egui::CornerRadius::same(8), 1.0));
        let mut bounds = RECT::default();
        let kind = unsafe { GetWindowRgnBox(hwnd, &mut bounds) };
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        assert_ne!(kind, SIMPLEREGION);
        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (10, 10, 130, 42)
        );
    }
}
