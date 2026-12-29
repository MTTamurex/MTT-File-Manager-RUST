//! Non-activating, opaque viewport owned by the file manager. Only the preview
//! receives a rounded window region; the main window and MPV keep their styles.
use crate::infrastructure::windows::{surface_region, window_cloak::set_window_cloaked};
use eframe::egui;
use std::cell::Cell;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, DeleteObject, RedrawWindow, SetWindowRgn, RDW_INTERNALPAINT,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, EnumThreadWindows, GetWindowLongPtrW, GetWindowTextW, SetWindowLongPtrW,
    SetWindowPos, GWLP_HWNDPARENT, GWL_EXSTYLE, GWL_STYLE, HTTRANSPARENT, HWND_TOP, HWND_TOPMOST,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, WINDOWPOS,
    WM_ERASEBKGND, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST, WM_WINDOWPOSCHANGED, WS_CAPTION,
    WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_WINDOWEDGE,
    WS_THICKFRAME, WS_VISIBLE,
};

pub(super) const TITLE: &str = "MTT Window Drag Preview";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Phase {
    Cloaked,
    Tooltip(u64),
    Handoff,
    Moving { after: f64 },
    Released,
    Restoring { until: f64 },
}

#[derive(Clone, Copy)]
pub(super) struct Preview {
    owner: HWND,
    pub(super) handle: egui::Id,
    pub(super) hwnd: HWND,
    pub(super) size_px: egui::Vec2,
    scale: f32,
    pub(super) phase: Phase,
}

thread_local! {
    static ACTIVE: Cell<Option<Preview>> = const { Cell::new(None) };
}

pub(super) fn active(owner: HWND) -> Option<Preview> {
    ACTIVE.get().filter(|preview| preview.owner == owner)
}

pub(super) fn moving() -> Option<Preview> {
    ACTIVE
        .get()
        .filter(|p| matches!(p.phase, Phase::Handoff | Phase::Moving { .. }))
}

impl Preview {
    pub(super) fn request_redraw(self) {
        // Queue a paint for winit without erasing or synchronously presenting.
        unsafe {
            let _ = RedrawWindow(Some(self.hwnd), None, None, RDW_INTERNALPAINT);
        }
    }

    pub(super) fn fits(self, size: egui::Vec2, scale: f32) -> bool {
        // The same layout can straddle a half-pixel as egui rounds the
        // position and content separately. Keep the original physical size.
        self.scale == scale && (self.size_px - size * scale).abs().max_elem() < 1.0
    }

    pub(super) fn resize(&mut self, size_px: egui::Vec2, scale: f32, radius: f32) -> bool {
        // Progress can reflow and a hover card can gain a thumbnail.
        // Let eframe resize the existing viewport with the new layout.
        if self.scale != scale
            || !matches!(
                self.phase,
                Phase::Handoff | Phase::Moving { .. } | Phase::Tooltip(_)
            )
            || !set_region(self.hwnd, size_px, scale, radius)
        {
            return false;
        }
        self.size_px = size_px;
        ACTIVE.set(Some(*self));
        true
    }

    pub(super) fn set_phase(mut self, phase: Phase) -> bool {
        if self.phase == phase {
            return true;
        }
        let cloak = phase == Phase::Cloaked;
        if cloak != (self.phase == Phase::Cloaked) && !set_window_cloaked(self.hwnd, cloak) {
            return false;
        }
        self.phase = phase;
        ACTIVE.set(Some(self));
        true
    }
}

pub(super) fn refresh_interval() -> f64 {
    let mut timing = DWM_TIMING_INFO {
        cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // Composition timing is desktop-wide. Query it only at the handoffs.
    if unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut timing) }.is_ok() {
        let rate = timing.rateRefresh;
        if rate.uiNumerator > 0 && rate.uiDenominator > 0 {
            return f64::from(rate.uiDenominator) / f64::from(rate.uiNumerator);
        }
    }
    1.0 / 60.0
}

pub(super) fn position(owner: HWND, origin: egui::Pos2, scale: f32) -> Option<POINT> {
    let mut point = POINT {
        x: (origin.x * scale).round() as i32,
        y: (origin.y * scale).round() as i32,
    };
    unsafe { ClientToScreen(owner, &mut point) }
        .as_bool()
        .then_some(point)
}

// eframe exposes only the root HWND. Find the new hidden viewport once on
// this UI thread; WM_NCDESTROY clears the handle before Windows can reuse it.
fn find_hidden() -> Option<HWND> {
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        if GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_VISIBLE.0 as isize != 0 {
            return BOOL(1);
        }
        let mut title = [0u16; 64];
        let count = GetWindowTextW(hwnd, &mut title) as usize;
        if title[..count].iter().copied().eq(TITLE.encode_utf16()) {
            *(data.0 as *mut Option<HWND>) = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut result = None;
    // SAFETY: EnumThreadWindows invokes visit synchronously on this thread.
    unsafe {
        let _ = EnumThreadWindows(
            GetCurrentThreadId(),
            Some(visit),
            LPARAM(&mut result as *mut Option<HWND> as isize),
        );
    }
    result
}

unsafe extern "system" fn preview_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match msg {
        // egui-winit enables the undecorated shadow on Windows even with
        // has_shadow(false). Its one-pixel client offset exposes a white
        // strip above the frame. The preview owns the entire window rect.
        WM_NCCALCSIZE => LRESULT(0),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_NCDESTROY => {
            if ACTIVE.get().is_some_and(|preview| preview.hwnd == hwnd) {
                ACTIVE.set(None);
            }
            let _ = RemoveWindowSubclass(hwnd, Some(preview_proc), id);
            DefSubclassProc(hwnd, msg, wparam, lparam)
        }
        // winit requests a repaint for every Moved event. A pure move of
        // this paint-only viewport can reuse the existing compositor image.
        WM_WINDOWPOSCHANGED
            if (*(lparam.0 as *const WINDOWPOS))
                .flags
                .contains(SWP_NOSIZE | SWP_NOZORDER) =>
        {
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefSubclassProc(hwnd, msg, wparam, lparam),
    }
}

fn set_region(hwnd: HWND, size_px: egui::Vec2, scale: f32, radius: f32) -> bool {
    let diameter = (2.0 * radius * scale).round() as i32;
    let region = surface_region::rounded_region(0, 0, size_px.x as i32, size_px.y as i32, diameter);
    if region.is_invalid() {
        return false;
    }
    // Windows takes ownership only on success.
    unsafe {
        if SetWindowRgn(hwnd, Some(region), false) == 0 {
            let _ = DeleteObject(region.into());
            return false;
        }
    }
    true
}

pub(super) fn prepare(
    owner: HWND,
    handle: egui::Id,
    position: POINT,
    size_px: egui::Vec2,
    scale: f32,
    radius: f32,
) -> Option<Preview> {
    let hwnd = find_hidden().filter(|&hwnd| hwnd != owner)?;
    if !set_window_cloaked(hwnd, true) {
        return None;
    }
    // SAFETY: only the hidden preview on this thread is modified. The subclass
    // stores no borrowed state and dies with the viewport.
    unsafe {
        if !SetWindowSubclass(hwnd, Some(preview_proc), 1, 0).as_bool() {
            return None;
        }
        SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
        if GetWindowLongPtrW(hwnd, GWLP_HWNDPARENT) != owner.0 as isize {
            return None;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) & !((WS_CAPTION | WS_THICKFRAME).0 as isize);
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE)
            & !((WS_EX_WINDOWEDGE | WS_EX_APPWINDOW).0 as isize);
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            ex | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize,
        );
        if !set_region(hwnd, size_px, scale, radius) {
            return None;
        }
        let above = if GetWindowLongPtrW(owner, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0 {
            HWND_TOPMOST
        } else {
            HWND_TOP
        };
        SetWindowPos(
            hwnd,
            Some(above),
            position.x,
            position.y,
            size_px.x as i32,
            size_px.y as i32,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
        )
        .ok()?;
    }
    Some(Preview {
        owner,
        handle,
        hwnd,
        size_px,
        scale,
        phase: Phase::Cloaked,
    })
}

pub(super) fn move_to(hwnd: HWND, position: POINT) -> bool {
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            position.x,
            position.y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
        )
        .is_ok()
    }
}
