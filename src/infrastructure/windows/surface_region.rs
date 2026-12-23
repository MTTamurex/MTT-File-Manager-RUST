//! Window region of a native video surface: the visible part (clip) minus
//! rounded cutouts where egui overlays must show through.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, HRGN, RGN_DIFF,
};

/// Rounded rectangle in surface coordinates (physical pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cutout {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub corner_diameter: i32,
}

/// The moving preview and its stationary cutout must cover identical pixels.
/// GDI stops one pixel short of the exclusive right and bottom bounds.
/// The caller owns the region until a successful SetWindowRgn.
pub(crate) fn rounded_region(left: i32, top: i32, right: i32, bottom: i32, diameter: i32) -> HRGN {
    unsafe {
        CreateRoundRectRgn(
            left,
            top,
            right.saturating_add(1),
            bottom.saturating_add(1),
            diameter,
            diameter,
        )
    }
}

/// Visible part `(left, top, right, bottom)` of a surface at client position
/// `(x, y)` with `size`, inside a client area of `client_size`, in surface
/// coordinates. `None` when the whole surface is inside.
pub fn clip_to_client(
    (x, y): (i32, i32),
    (width, height): (i32, i32),
    (client_width, client_height): (i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let left = (-x).clamp(0, width);
    let top = (-y).clamp(0, height);
    let right = (client_width - x).clamp(left, width);
    let bottom = (client_height - y).clamp(top, height);
    (left != 0 || top != 0 || right != width || bottom != height)
        .then_some((left, top, right, bottom))
}

/// Applies the region to `hwnd`. Returns false when Windows rejected it.
pub fn apply(
    hwnd: HWND,
    (width, height): (i32, i32),
    clip: Option<(i32, i32, i32, i32)>,
    cutouts: &[Cutout],
) -> bool {
    unsafe {
        if cutouts.is_empty() && clip.is_none() {
            return SetWindowRgn(hwnd, None, true) != 0;
        }
        let (left, top, right, bottom) = clip.unwrap_or((0, 0, width.max(1), height.max(1)));
        let window_region = CreateRectRgn(left, top, right, bottom);
        if window_region.is_invalid() {
            return false;
        }
        for rect in cutouts {
            let cutout = rounded_region(
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                rect.corner_diameter,
            );
            if !cutout.is_invalid() {
                let _ = CombineRgn(
                    Some(window_region),
                    Some(window_region),
                    Some(cutout),
                    RGN_DIFF,
                );
                let _ = DeleteObject(cutout.into());
            }
        }
        if SetWindowRgn(hwnd, Some(window_region), true) != 0 {
            // Windows owns window_region after a successful call.
            true
        } else {
            let _ = DeleteObject(window_region.into());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_inside_the_client_area_needs_no_clip() {
        assert_eq!(clip_to_client((10, 20), (300, 200), (800, 600)), None);
    }

    #[test]
    fn rounded_window_covers_the_video_up_to_its_right_and_bottom_edges() {
        use windows::core::w;
        use windows::Win32::Foundation::RECT;
        use windows::Win32::Graphics::Gdi::{GetWindowRgnBox, NULLREGION, SIMPLEREGION};
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};

        // SAFETY: this thread owns the hidden test window.
        unsafe {
            let hwnd = CreateWindowExW(
                Default::default(),
                w!("static"),
                w!(""),
                WS_POPUP,
                0,
                0,
                200,
                120,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let mut bounds = RECT::default();
            let mut cut = Cutout {
                left: -300,
                top: -200,
                right: 80,
                bottom: 200,
                corner_diameter: 40,
            };
            assert!(apply(hwnd, (200, 120), None, &[cut]));
            assert_eq!(GetWindowRgnBox(hwnd, &mut bounds), SIMPLEREGION);
            assert_eq!((bounds.left, bounds.right), (80, 200));
            cut.right = 300;
            cut.bottom = 60;
            assert!(apply(hwnd, (200, 120), None, &[cut]));
            assert_eq!(GetWindowRgnBox(hwnd, &mut bounds), SIMPLEREGION);
            assert_eq!((bounds.top, bounds.bottom), (60, 120));
            cut.bottom = 120;
            assert!(apply(hwnd, (200, 120), None, &[cut]));
            assert_eq!(GetWindowRgnBox(hwnd, &mut bounds), NULLREGION);
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn surface_is_clipped_to_the_client_area_on_every_edge() {
        // Overhangs right and bottom.
        assert_eq!(
            clip_to_client((700, 500), (300, 200), (800, 600)),
            Some((0, 0, 100, 100))
        );
        // Overhangs left and top.
        assert_eq!(
            clip_to_client((-50, -20), (300, 200), (800, 600)),
            Some((50, 20, 300, 200))
        );
        // Entirely outside: an empty region hides it.
        assert_eq!(
            clip_to_client((900, 10), (300, 200), (800, 600)),
            Some((0, 0, 0, 200))
        );
    }
}
