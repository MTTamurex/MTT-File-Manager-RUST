//! Windows sends non-client mouse messages over the resize borders. Observe
//! those separately so the panels can react without changing resize handling.

use std::cell::Cell;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{RedrawWindow, ScreenToClient, RDW_INTERNALPAINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HTLEFT, HTRIGHT, WM_ENTERSIZEMOVE, WM_MOUSEMOVE, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE,
    WM_SHOWWINDOW, WM_SIZE,
};

/// Side and vertical position in client pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResizeEdgeHover {
    Left(i32),
    Right(i32),
}

// The main window procedure and egui run on the same thread.
thread_local! {
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static HOVER: Cell<Option<ResizeEdgeHover>> = const { Cell::new(None) };
}

pub(crate) fn track_resize_edges(enabled: bool) -> Option<ResizeEdgeHover> {
    ENABLED.set(enabled);
    if !enabled {
        HOVER.set(None);
    }
    HOVER.get()
}

pub(super) fn observe(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) {
    let next = match msg {
        WM_NCMOUSEMOVE if ENABLED.get() => edge_at(hwnd, wparam, lparam),
        WM_NCMOUSELEAVE | WM_MOUSEMOVE | WM_ENTERSIZEMOVE | WM_SIZE | WM_SHOWWINDOW => None,
        _ => return,
    };
    let previous = HOVER.get();
    if previous == next {
        return;
    }
    if previous.is_none() {
        // The pointer can leave straight for the desktop without another client event.
        let mut tracking = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_NONCLIENT | TME_LEAVE,
            hwndTrack: hwnd,
            ..Default::default()
        };
        if unsafe { TrackMouseEvent(&mut tracking) }.is_err() {
            return;
        }
    }
    HOVER.set(next);
    // winit doesn't schedule a frame for non-client mouse movement.
    unsafe {
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_INTERNALPAINT);
    }
}

fn edge_at(hwnd: HWND, hit: WPARAM, lparam: LPARAM) -> Option<ResizeEdgeHover> {
    let side = match hit.0 as u32 {
        HTLEFT => ResizeEdgeHover::Left,
        HTRIGHT => ResizeEdgeHover::Right,
        _ => return None,
    };
    // WM_NCMOUSEMOVE packs signed screen coordinates, including on secondary monitors.
    let mut pos = POINT {
        x: lparam.0 as i16 as i32,
        y: (lparam.0 >> 16) as i16 as i32,
    };
    unsafe { ScreenToClient(hwnd, &mut pos) }
        .as_bool()
        .then(|| side(pos.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, HTTOPLEFT, WS_POPUP,
    };

    #[test]
    fn native_resize_hits_report_hover_until_the_pointer_leaves() {
        // A hidden borderless window at negative screen coordinates. No cursor movement.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("Edge hover test"),
                WS_POPUP,
                -900,
                -700,
                800,
                600,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let motion = |x, y, expected_hit| {
            let mut point = POINT { x, y };
            assert!(unsafe { ClientToScreen(hwnd, &mut point) }.as_bool());
            let pos = LPARAM(((point.y as u16 as isize) << 16) | point.x as u16 as isize);
            let hit = super::super::hit_test::handle(hwnd, pos);
            assert_eq!(hit.0, expected_hit as isize);
            observe(hwnd, WM_NCMOUSEMOVE, WPARAM(hit.0 as usize), pos);
        };
        motion(2, 150, HTLEFT);
        assert_eq!(track_resize_edges(true), None);
        for leave in [WM_NCMOUSELEAVE, WM_MOUSEMOVE, WM_ENTERSIZEMOVE, WM_SIZE] {
            motion(2, 150, HTLEFT);
            assert_eq!(track_resize_edges(true), Some(ResizeEdgeHover::Left(150)));
            motion(798, 250, HTRIGHT);
            assert_eq!(track_resize_edges(true), Some(ResizeEdgeHover::Right(250)));
            observe(hwnd, leave, WPARAM(0), LPARAM(0));
            assert_eq!(track_resize_edges(true), None);
        }
        motion(2, 2, HTTOPLEFT);
        assert_eq!(track_resize_edges(true), None);
        motion(798, 250, HTRIGHT);
        assert_eq!(track_resize_edges(false), None);
        unsafe { DestroyWindow(hwnd) }.unwrap();
    }
}
