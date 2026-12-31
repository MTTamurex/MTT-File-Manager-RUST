//! Submit the new root frame during WM_NCCALCSIZE, then publish it when
//! WM_WINDOWPOSCHANGED makes the matching client area available.

mod bitmap;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::sync::{Arc, OnceLock, Weak};

use crate::gpu_backend::tuning::{Dx12Swapchain, PresentTuning};
use eframe::egui_wgpu::winit::live_resize::{self, Frame, SwapchainFrame, Target};
use eframe::wgpu::{Backend, TextureFormat};
use windows::core::{s, w};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    RedrawWindow, RDW_INTERNALPAINT, RDW_INVALIDATE, RDW_NOCHILDREN, RDW_NOINTERNALPAINT,
    RDW_VALIDATE,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::UI::Shell::DefSubclassProc;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, NCCALCSIZE_PARAMS, WM_CANCELMODE, WM_DPICHANGED, WM_NCCALCSIZE, WM_PAINT,
    WM_WINDOWPOSCHANGED,
};
use winit::platform::windows::WindowExtWindows;
use winit::window::Window;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Drag(Target),
    Reconfigure,
    Refresh(u8),
}

// After resizing, the first few presents can hold a frame for an extra
// refresh. Give the default triple-buffered surface a full cycle at the
// final size before returning to event-driven painting.
const FINAL_PAINTS: u8 = 3;

// One manager per UI thread. Never borrow the state across a call into Win32:
// creating a child or presenting a frame can deliver nested window messages.
thread_local! {
    static ROOT: RefCell<Option<(Weak<Window>, Target)>> = const { RefCell::new(None) };
    static PHASE: Cell<Phase> = const { Cell::new(Phase::Idle) };
    static PENDING: Cell<Option<Pending>> = const { Cell::new(None) };
    static BITMAP: RefCell<Option<bitmap::Layer>> = const { RefCell::new(None) };
}

/// Register the manager's root window on its event thread. The subclass only
/// opts it into early rendering for the duration of a native resize.
pub fn configure(window: &Arc<Window>, backend: Backend, format: TextureFormat) {
    let target = match backend {
        // A swapchain bound directly to the HWND stretches to fit it. Only
        // a DirectComposition visual can keep a larger backing allocation.
        Backend::Dx12 if PresentTuning::from_env().swapchain != Dx12Swapchain::Hwnd => {
            Target::Swapchain
        }
        Backend::Vulkan if live_resize::supports_bitmap(format) => Target::Bitmap,
        _ => return,
    };
    ROOT.replace(Some((Arc::downgrade(window), target)));
}

fn begin() -> Option<Target> {
    let (window, target) = ROOT.with_borrow(|root| {
        let (window, target) = root.as_ref()?;
        Some((window.upgrade()?, *target))
    })?;
    window.set_present_before_resize(true);
    PHASE.set(Phase::Drag(target));
    Some(target)
}

fn stop() {
    if matches!(PHASE.replace(Phase::Idle), Phase::Drag(_)) {
        let window = ROOT.with_borrow(|root| root.as_ref()?.0.upgrade());
        if let Some(window) = window {
            window.set_present_before_resize(false);
        }
    }
    PENDING.set(None);
}

pub(super) fn reset() {
    stop();
    ROOT.replace(None);
    BITMAP.replace(None);
}

pub(super) fn end(hwnd: HWND) {
    let Phase::Drag(target) = PHASE.get() else {
        return;
    };
    stop();
    if let Some(layer) = BITMAP.take() {
        if client_size(hwnd) == Some(layer.size) {
            layer.seed_owner(hwnd);
            BITMAP.replace(Some(layer));
        }
        // Let the modal loop return before recreating the Vulkan swapchain.
        queue_paint(hwnd, Phase::Reconfigure);
    } else if target == Target::Swapchain {
        queue_paint(hwnd, Phase::Refresh(FINAL_PAINTS));
    } else {
        // Resume any work coalesced with the last synchronous resize paint.
        unsafe {
            let _ = RedrawWindow(Some(hwnd), None, None, RDW_INTERNALPAINT | RDW_NOCHILDREN);
        }
    }
}

fn queue_paint(hwnd: HWND, phase: Phase) {
    PHASE.set(phase);
    let flags = RDW_INVALIDATE | RDW_INTERNALPAINT | RDW_NOCHILDREN;
    if !unsafe { RedrawWindow(Some(hwnd), None, None, flags) }.as_bool() {
        PHASE.set(Phase::Idle);
        BITMAP.replace(None);
    }
}

pub(super) fn handle(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let target = match PHASE.get() {
        Phase::Drag(target) => target,
        // Start on the first size calculation. Windows can also restore the
        // original rectangle between WM_CANCELMODE and WM_EXITSIZEMOVE.
        _ if msg == WM_NCCALCSIZE
            && wp.0 != 0
            && lp.0 != 0
            && super::is_in_size_move()
            && !super::redraw_suppression::is_active() =>
        {
            begin()?
        }
        phase @ (Phase::Reconfigure | Phase::Refresh(_)) if msg == WM_PAINT => {
            let remaining = if let Phase::Refresh(count) = phase {
                // Copy-based Vulkan drivers can skip pixels covered by the
                // child. Uncover the client before counting these paints.
                BITMAP.replace(None);
                if count == 1 {
                    PHASE.set(Phase::Idle);
                    return None;
                }
                count - 1
            } else {
                FINAL_PAINTS
            };
            let result = unsafe { DefSubclassProc(hwnd, msg, wp, lp) };
            // A nested message may already have started another drag.
            if PHASE.get() == phase {
                queue_paint(hwnd, Phase::Refresh(remaining));
            }
            return Some(result);
        }
        _ => return None,
    };
    match msg {
        WM_CANCELMODE | WM_DPICHANGED => {
            end(hwnd);
            None
        }
        WM_NCCALCSIZE if wp.0 != 0 && lp.0 != 0 => {
            PENDING.set(None);
            let (result, frame) =
                live_resize::prepare(target, || unsafe { DefSubclassProc(hwnd, msg, wp, lp) });
            if PHASE.get() != Phase::Drag(target) {
                return Some(result);
            }
            if let Some(frame) = frame.and_then(|frame| Pending::prepare(hwnd, frame)) {
                wait_for_compositor();
                PENDING.set(Some(frame));
            } else {
                // SAFETY: for WM_NCCALCSIZE with a nonzero wParam the first
                // rectangle is the proposed client area after default handling.
                let rect = unsafe { (*(lp.0 as *const NCCALCSIZE_PARAMS)).rgrc[0] };
                let size = [
                    rect.right.abs_diff(rect.left),
                    rect.bottom.abs_diff(rect.top),
                ];
                if client_size(hwnd) != Some(size) {
                    // Release winit's suppression of the matching WM_SIZE if
                    // rendering, readback or creating the child failed.
                    stop();
                    BITMAP.replace(None);
                }
            }
            Some(result)
        }
        WM_WINDOWPOSCHANGED => {
            let frame = PENDING.take()?;
            super::super::owned_surface::on_prepared_resize(hwnd);
            if !frame.publish(hwnd) {
                stop();
                BITMAP.replace(None);
                return None;
            }
            // WM_MOVE/WM_SIZE may request an internal paint. Coalesce it with
            // the frame we just presented, leaving the video child untouched.
            let result = unsafe { DefSubclassProc(hwnd, msg, wp, lp) };
            unsafe {
                let _ = RedrawWindow(
                    Some(hwnd),
                    None,
                    None,
                    RDW_VALIDATE | RDW_NOINTERNALPAINT | RDW_NOCHILDREN,
                );
            }
            Some(result)
        }
        WM_PAINT if target == Target::Bitmap && BITMAP.with_borrow(Option::is_some) => {
            let (result, frame) =
                live_resize::prepare(target, || unsafe { DefSubclassProc(hwnd, msg, wp, lp) });
            if let Some(frame) = frame {
                if PHASE.get() == Phase::Drag(target)
                    && !Pending::prepare(hwnd, frame).is_some_and(|frame| frame.publish(hwnd))
                {
                    end(hwnd);
                }
            }
            Some(result)
        }
        _ => None,
    }
}

fn client_size(hwnd: HWND) -> Option<[u32; 2]> {
    let mut client = RECT::default();
    unsafe { GetClientRect(hwnd, &mut client) }.ok()?;
    Some([client.right as u32, client.bottom as u32])
}

enum Pending {
    Swapchain(SwapchainFrame),
    Bitmap(bitmap::Layer),
}

impl Pending {
    fn prepare(hwnd: HWND, frame: Frame) -> Option<Self> {
        match frame {
            Frame::Swapchain(frame) => Some(Self::Swapchain(frame)),
            Frame::Bitmap(frame) => {
                // Creating the first child after the size change costs a
                // composition interval and exposes a strip of the old frame.
                let layer = frame
                    .with_pixels(|pixels| bitmap::Layer::prepare(hwnd, BITMAP.take(), pixels))?;
                Some(Self::Bitmap(layer))
            }
        }
    }

    fn publish(self, hwnd: HWND) -> bool {
        let size = match &self {
            Self::Swapchain(frame) => frame.size,
            Self::Bitmap(layer) => layer.size,
        };
        if client_size(hwnd) != Some(size) {
            return false;
        }
        match self {
            Self::Swapchain(frame) => frame.present(),
            Self::Bitmap(layer) => {
                if !layer.show() {
                    return false;
                }
                BITMAP.replace(Some(layer));
            }
        }
        true
    }
}

// Windows 11 exposes the start of the composition interval. Wait only when
// a frame is ready and before Windows changes geometry, never on normal paints.
pub(crate) fn wait_for_compositor() {
    type Clock = unsafe extern "system" fn(u32, *const std::ffi::c_void, u32) -> u32;
    static CLOCK: OnceLock<Option<Clock>> = OnceLock::new();
    // SAFETY: retain the system library for the cached function's lifetime.
    // Older Windows versions can still use the paired resize messages.
    let clock = CLOCK.get_or_init(|| unsafe {
        let module = LoadLibraryExW(w!("dcomp.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let proc = GetProcAddress(module, s!("DCompositionWaitForCompositorClock"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            Clock,
        >(proc))
    });
    if let Some(wait) = clock {
        unsafe {
            wait(0, std::ptr::null(), 32);
        }
    }
}
