//! Window subclass for borderless resize handling on Windows
//!
//! This module provides native Windows message handling for borderless windows.
//! It intercepts WM_NCHITTEST to provide resize borders when decorations are disabled.
//! It also tracks WM_ENTERSIZEMOVE/WM_EXITSIZEMOVE for UI optimization during resize.
//!
//! # Layout Freeze System
//! To prevent sidebar width corruption during minimize/restore, this module implements
//! a phase-based layout freeze:
//! - Normal: Layout can be mutated freely
//! - Minimized: Layout mutations frozen, snapshot preserved
//! - Restoring: First frame(s) after restore, still frozen until valid dimensions confirmed
//!
//! # Why This Is Required
//! - egui/winit cannot handle native window chrome
//! - winit returns HTCLIENT for entire borderless window
//! - Windows needs edge codes (HTLEFT, HTRIGHT, etc.) for resize cursors/behavior
//! - During minimize, client area is 0x0 which corrupts egui layout calculations

mod background;
mod edge_hover;
mod hit_test;
mod live_resize;
pub use live_resize::configure as configure_live_resize;
#[cfg(test)]
pub(crate) use live_resize::wait_for_compositor;
mod present_invalidation;
pub use present_invalidation::set_cross_adapter_presentation;
mod redraw_suppression;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    IsIconic, MINMAXINFO, SWP_NOSIZE, WINDOWPOS, WM_CANCELMODE, WM_COPYDATA,
    WM_DWMCOMPOSITIONCHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_NCACTIVATE,
    WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_PAINT, WM_SETTINGCHANGE, WM_SIZE,
    WM_SYSCOMMAND, WM_THEMECHANGED, WM_WINDOWPOSCHANGING,
};

pub use background::{is_backgrounded, mark_hidden_to_tray};
pub(crate) use edge_hover::{track_resize_edges, ResizeEdgeHover};
pub use hit_test::{
    clear_caption_drag_region, is_native_caption_drag_enabled, set_caption_drag_region_px,
    set_native_caption_drag_enabled,
};
#[cfg(test)]
pub(crate) use hit_test::{handle as test_hit, is_caption_drag_region_active};

/// SIZE_MINIMIZED constant (wParam for WM_SIZE when window is minimized)
const SIZE_MINIMIZED: usize = 1;
/// SIZE_RESTORED constant (wParam for WM_SIZE when window is restored)
const SIZE_RESTORED: usize = 0;
/// SIZE_MAXIMIZED constant (wParam for WM_SIZE when window is maximized)
const SIZE_MAXIMIZED: usize = 2;
const SC_COMMAND_MASK: usize = 0xFFF0;
const SC_MINIMIZE_CMD: usize = 0xF020;
const SC_RESTORE_CMD: usize = 0xF120;
const MIN_TRACK_WIDTH_PX: i32 = 800;
const MIN_TRACK_HEIGHT_PX: i32 = 520;

/// Subclass ID for our borderless handler
const BORDERLESS_SUBCLASS_ID: usize = 1;

// ============================================================================
// LAYOUT FREEZE SYSTEM
// ============================================================================

/// Layout phase for sidebar state management.
/// Prevents layout corruption during minimize/restore cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum WindowLayoutPhase {
    /// Normal operation - layout can be mutated
    Normal = 0,
    /// Window is minimized - layout frozen, using snapshot
    Minimized = 1,
    /// First frame(s) after restore - still frozen until dimensions valid
    Restoring = 2,
}

impl From<u8> for WindowLayoutPhase {
    fn from(val: u8) -> Self {
        match val {
            1 => WindowLayoutPhase::Minimized,
            2 => WindowLayoutPhase::Restoring,
            _ => WindowLayoutPhase::Normal,
        }
    }
}

/// Snapshot of sidebar widths taken before minimize.
/// Used to restore exact state after restore.
#[derive(Debug, Clone, Copy, Default)]
pub struct SidebarSnapshot {
    pub left_width: f32,
    pub right_width: f32,
    pub valid: bool,
}

// ============================================================================
// STATIC STATE
// ============================================================================

/// Flag to track if subclass is installed (prevents double-install)
static SUBCLASS_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Flag to track if window is currently being resized or dragged
/// Set true on WM_ENTERSIZEMOVE, false on WM_EXITSIZEMOVE
static IS_IN_SIZE_MOVE: AtomicBool = AtomicBool::new(false);
/// Latched when a move/resize starts so the UI can observe the event even if
/// Windows suppresses application frames during the modal move loop.
static SIZE_MOVE_STARTED: AtomicBool = AtomicBool::new(false);

/// Current layout phase (atomic for lock-free read)
static LAYOUT_PHASE: AtomicU8 = AtomicU8::new(0); // 0 = Normal

/// Sidebar snapshot protected by mutex (written only on minimize)
static SIDEBAR_SNAPSHOT: Mutex<SidebarSnapshot> = Mutex::new(SidebarSnapshot {
    left_width: 200.0,
    right_width: 300.0,
    valid: false,
});

// ============================================================================
// EXTERNAL OPEN REQUESTS (WM_COPYDATA from child processes)
// ============================================================================

/// Magic `dwData` value identifying our own WM_COPYDATA "open path" payloads
/// ("MTTF" in ASCII). Anything else is left to default handling.
pub const OPEN_REQUEST_MAGIC: usize = 0x4D545446;
/// Hard cap on an accepted WM_COPYDATA payload (a path never needs more).
const OPEN_REQUEST_MAX_BYTES: u32 = 8192;
const OPEN_REQUEST_QUEUE_CAPACITY: usize = 64;

/// Paths queued by WM_COPYDATA, drained by the UI update loop.
static PENDING_OPEN_REQUESTS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Take the oldest queued path without discarding later requests.
pub fn take_pending_open_request() -> Option<String> {
    match PENDING_OPEN_REQUESTS.lock() {
        Ok(mut queue) => queue.pop_front(),
        Err(_) => None,
    }
}

// ============================================================================
// PUBLIC API
// ============================================================================

/// Check if the window is currently being resized or dragged.
/// Use this to gate expensive rendering during resize operations.
#[inline]
pub fn is_in_size_move() -> bool {
    IS_IN_SIZE_MOVE.load(Ordering::Relaxed)
}

#[inline]
pub fn take_size_move_started() -> bool {
    SIZE_MOVE_STARTED.swap(false, Ordering::AcqRel)
}

/// Get the current layout phase.
/// Use this to determine if layout mutations are allowed.
#[inline]
pub fn layout_phase() -> WindowLayoutPhase {
    WindowLayoutPhase::from(LAYOUT_PHASE.load(Ordering::Relaxed))
}

/// Check if layout is currently frozen (Minimized or Restoring).
/// When frozen, sidebar widths should NOT be updated from UI calculations.
#[inline]
pub fn is_layout_frozen() -> bool {
    LAYOUT_PHASE.load(Ordering::Relaxed) != 0
}

/// Check if the window is currently minimized.
/// Legacy API - prefer is_layout_frozen() or layout_phase().
#[inline]
pub fn is_minimized() -> bool {
    LAYOUT_PHASE.load(Ordering::Relaxed) == WindowLayoutPhase::Minimized as u8
}

/// Freeze the layout and save sidebar widths before minimize.
/// Call this with current sidebar widths BEFORE the window is minimized.
pub fn freeze_layout(left_width: f32, right_width: f32) {
    if let Ok(mut snapshot) = SIDEBAR_SNAPSHOT.lock() {
        snapshot.left_width = left_width;
        snapshot.right_width = right_width;
        snapshot.valid = true;
    }
    LAYOUT_PHASE.store(WindowLayoutPhase::Minimized as u8, Ordering::SeqCst);
}

/// Get the frozen sidebar snapshot.
/// Returns the last valid sidebar widths before minimize.
pub fn get_frozen_sidebar_widths() -> (f32, f32) {
    if let Ok(snapshot) = SIDEBAR_SNAPSHOT.lock() {
        if snapshot.valid {
            return (snapshot.left_width, snapshot.right_width);
        }
    }
    // Fallback to reasonable defaults
    (200.0, 300.0)
}

/// Attempt to unfreeze layout (transition from Restoring to Normal).
/// Only succeeds if dimensions are valid (width > 0, height > 0).
/// Returns true if layout is now Normal (unfrozen).
pub fn try_unfreeze_layout(available_width: f32, available_height: f32) -> bool {
    let current_phase = LAYOUT_PHASE.load(Ordering::Relaxed);

    // Only transition from Restoring to Normal
    if current_phase == WindowLayoutPhase::Restoring as u8 {
        // Require valid dimensions
        if available_width > 100.0 && available_height > 100.0 {
            LAYOUT_PHASE.store(WindowLayoutPhase::Normal as u8, Ordering::SeqCst);
            return true;
        }
    }

    current_phase == WindowLayoutPhase::Normal as u8
}

fn mark_layout_minimized() {
    LAYOUT_PHASE.store(WindowLayoutPhase::Minimized as u8, Ordering::SeqCst);
}

fn mark_layout_restoring() {
    let current = LAYOUT_PHASE.load(Ordering::Relaxed);
    if current == WindowLayoutPhase::Minimized as u8 {
        crate::app::state::cancel_pending_working_set_trim_for_native_restore();
        LAYOUT_PHASE.store(WindowLayoutPhase::Restoring as u8, Ordering::SeqCst);
    }
}

/// Install the borderless window subclass on the given HWND.
///
/// This intercepts WM_NCHITTEST to provide resize borders.
/// Safe to call multiple times - will only install once.
///
/// # Safety
/// HWND must be a valid window handle from the current process.
pub fn install_borderless_subclass(hwnd: HWND) -> bool {
    // Atomically claim the install slot. If another thread already installed
    // (or is mid-install), this returns Err and we report success.
    if SUBCLASS_INSTALLED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return true; // Already installed
    }

    // SAFETY: We pass a valid HWND, a valid callback, and our subclass ID.
    // The callback follows Windows calling convention via `extern "system"`.
    let result = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(borderless_subclass_proc),
            BORDERLESS_SUBCLASS_ID,
            0, // No extra data needed
        )
    };

    if result.as_bool() {
        present_invalidation::enable();
        true
    } else {
        // Roll back the claim so a future caller may retry.
        SUBCLASS_INSTALLED.store(false, Ordering::Release);
        log::error!("Failed to install borderless window subclass");
        false
    }
}

/// Remove the borderless window subclass.
///
/// Call this on window close to clean up.
pub fn remove_borderless_subclass(hwnd: HWND) {
    live_resize::reset();
    track_resize_edges(false);
    IS_IN_SIZE_MOVE.store(false, Ordering::SeqCst);
    SIZE_MOVE_STARTED.store(false, Ordering::SeqCst);
    redraw_suppression::reset_for_remove(hwnd);

    if !SUBCLASS_INSTALLED.load(Ordering::SeqCst) {
        return;
    }

    // SAFETY: HWND is valid, we're removing our own subclass.
    unsafe {
        let _ = RemoveWindowSubclass(hwnd, Some(borderless_subclass_proc), BORDERLESS_SUBCLASS_ID);
    }
    SUBCLASS_INSTALLED.store(false, Ordering::SeqCst);
}

/// Subclass window procedure that handles WM_NCHITTEST for borderless resize.
///
/// # Message Handling
/// - WM_NCHITTEST: Returns edge/corner codes for resize zones, HTCLIENT otherwise
/// - WM_ENTERSIZEMOVE: Sets IS_IN_SIZE_MOVE flag (user started drag/resize)
/// - WM_EXITSIZEMOVE: Clears IS_IN_SIZE_MOVE flag (user finished drag/resize)
/// - All other messages: Passed to DefSubclassProc
extern "system" fn borderless_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid_subclass: usize,
    _dw_ref_data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        live_resize::reset();
        track_resize_edges(false);
        crate::infrastructure::windows::recycle_bin::unregister_change_notifications();
        super::association_changes::unregister();
        super::system_tray::coordinator::shutdown(hwnd);
        IS_IN_SIZE_MOVE.store(false, Ordering::SeqCst);
        SIZE_MOVE_STARTED.store(false, Ordering::SeqCst);
        redraw_suppression::reset_for_destroy();
        present_invalidation::disable();
        SUBCLASS_INSTALLED.store(false, Ordering::Release);
        unsafe {
            let _ =
                RemoveWindowSubclass(hwnd, Some(borderless_subclass_proc), BORDERLESS_SUBCLASS_ID);
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
    }

    present_invalidation::observe(hwnd, msg);
    edge_hover::observe(hwnd, msg, wparam, lparam);
    if let Some(result) = live_resize::handle(hwnd, msg, wparam, lparam) {
        return result;
    }

    if matches!(
        msg,
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED
    ) {
        crate::infrastructure::windows::device_change::notify_system_theme_changed();
    }

    // Owned popups (the docked video surface) track the client area as soon
    // as it moves or resizes, before egui lays out the next frame.
    if (msg == windows::Win32::UI::WindowsAndMessaging::WM_MOVE || msg == WM_SIZE)
        && !unsafe { IsIconic(hwnd).as_bool() }
    {
        super::owned_surface::on_owner_geometry(hwnd);
    }
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_SHOWWINDOW && lparam.0 == 0 {
        // lParam == 0: an explicit ShowWindow call, not an owner minimize/restore.
        super::owned_surface::on_owner_visibility(wparam.0 != 0);
    }

    if msg == windows::Win32::UI::WindowsAndMessaging::WM_TIMER
        && wparam.0 == super::owned_surface::TRANSITION_TIMER_ID
    {
        super::owned_surface::end_size_transition(hwnd, IS_IN_SIZE_MOVE.load(Ordering::Acquire));
        return LRESULT(0);
    }

    if msg == windows::Win32::UI::WindowsAndMessaging::WM_TIMER
        && wparam.0 == super::system_tray::coordinator::TIMER_ID
    {
        super::system_tray::coordinator::tick(hwnd);
        return LRESULT(0);
    }
    if msg == super::system_tray::coordinator::EXIT_MESSAGE {
        return LRESULT(isize::from(super::system_tray::coordinator::request_exit(
            hwnd,
        )));
    }

    if msg == super::system_tray::POPUP_CONTINUE_MESSAGE {
        super::system_tray::continue_popup(hwnd);
        return LRESULT(0);
    }

    if msg == super::system_tray::taskbar_created_message() {
        super::system_tray::restore_icon_after_taskbar_restart(hwnd);
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }

    if msg == redraw_suppression::REPLAY_MESSAGE {
        redraw_suppression::handle_replay(hwnd);
        return LRESULT(0);
    }

    if msg == super::system_tray::TRAY_CALLBACK_MESSAGE {
        super::system_tray::handle_callback(hwnd, lparam);
        return LRESULT(0);
    }

    if msg == crate::infrastructure::windows::recycle_bin::CHANGE_MESSAGE {
        crate::infrastructure::windows::recycle_bin::handle_change_message(wparam, lparam);
        return LRESULT(0);
    }

    if msg == super::association_changes::CHANGE_MESSAGE {
        super::association_changes::handle_change_message(wparam, lparam);
        return LRESULT(0);
    }

    if msg == super::app_instances::RESTORE_MESSAGE {
        super::system_tray::request_open(hwnd);
        return LRESULT(1);
    }

    if msg == WM_PAINT && redraw_suppression::is_active() {
        unsafe {
            let _ = ValidateRect(Some(hwnd), None);
        }
        return LRESULT(0);
    }

    if msg == WM_NCLBUTTONDOWN {
        redraw_suppression::note_non_client_press(hit_test::is_caption_code(wparam.0));
    }

    // "Open in main app" requests from child tools and the Explorer integration.
    // Only copy the payload and queue it; navigation happens in the UI loop.
    if msg == WM_COPYDATA {
        if let Some(accepted) =
            unsafe { super::system_tray::receive_packet(HWND(wparam.0 as *mut _), lparam) }
        {
            return LRESULT(isize::from(accepted));
        }
        let copy_data = lparam.0 as *const COPYDATASTRUCT;
        if !copy_data.is_null() {
            unsafe {
                let data = &*copy_data;
                if data.dwData == OPEN_REQUEST_MAGIC
                    && data.cbData > 0
                    && data.cbData <= OPEN_REQUEST_MAX_BYTES
                    && !data.lpData.is_null()
                {
                    let bytes =
                        std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
                    if let Ok(path) = std::str::from_utf8(bytes) {
                        if !path.trim().is_empty() {
                            let queued = PENDING_OPEN_REQUESTS
                                .lock()
                                .map(|mut queue| {
                                    if queue.len() >= OPEN_REQUEST_QUEUE_CAPACITY {
                                        return false;
                                    }
                                    queue.push_back(path.to_string());
                                    true
                                })
                                .unwrap_or(false);
                            if !queued {
                                return LRESULT(0);
                            }
                            // Restore/foreground now, while the sender's
                            // synchronous SendMessage is still in flight:
                            // the input queues are attached at this moment,
                            // so this thread may legally take the foreground.
                            super::system_tray::request_open(hwnd);
                            return LRESULT(1);
                        }
                    }
                }
            }
        }
        return LRESULT(0);
    }

    // Let default handling observe the modal-loop boundary before suppressing
    // redraw. Live edge resizing remains unaffected.
    if msg == WM_ENTERSIZEMOVE {
        IS_IN_SIZE_MOVE.store(true, Ordering::SeqCst);
        SIZE_MOVE_STARTED.store(true, Ordering::Release);
        let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        redraw_suppression::begin_caption_move();
        return result;
    }

    if msg == WM_EXITSIZEMOVE {
        let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        IS_IN_SIZE_MOVE.store(false, Ordering::SeqCst);
        live_resize::end(hwnd);
        super::owned_surface::schedule_end_size_transition(hwnd);
        redraw_suppression::end_caption_move(hwnd);
        return result;
    }

    if msg == WM_CANCELMODE {
        let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        if !IS_IN_SIZE_MOVE.load(Ordering::Acquire) {
            redraw_suppression::clear_pending_move();
        }
        return result;
    }

    if msg == WM_GETMINMAXINFO {
        let minmax = lparam.0 as *mut MINMAXINFO;
        if !minmax.is_null() {
            unsafe {
                (*minmax).ptMinTrackSize.x = (*minmax).ptMinTrackSize.x.max(MIN_TRACK_WIDTH_PX);
                (*minmax).ptMinTrackSize.y = (*minmax).ptMinTrackSize.y.max(MIN_TRACK_HEIGHT_PX);
            }
            return LRESULT(0);
        }
    }

    if msg == WM_WINDOWPOSCHANGING && !unsafe { IsIconic(hwnd).as_bool() } {
        let window_pos = lparam.0 as *mut WINDOWPOS;
        if !window_pos.is_null() {
            unsafe {
                if (*window_pos).flags & SWP_NOSIZE
                    == windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0)
                {
                    (*window_pos).cx = (*window_pos).cx.max(MIN_TRACK_WIDTH_PX);
                    (*window_pos).cy = (*window_pos).cy.max(MIN_TRACK_HEIGHT_PX);
                }
            }
        }
    }

    // Before a size change is applied, host the video surface as a child so
    // it moves in step with the window.
    if msg == WM_WINDOWPOSCHANGING {
        let window_pos = lparam.0 as *const WINDOWPOS;
        if !window_pos.is_null() {
            super::owned_surface::on_owner_pos_changing(
                hwnd,
                unsafe { &*window_pos },
                IS_IN_SIZE_MOVE.load(Ordering::Acquire),
            );
        }
    }

    if msg == WM_SYSCOMMAND {
        redraw_suppression::note_system_command(wparam.0);

        match wparam.0 & SC_COMMAND_MASK {
            SC_MINIMIZE_CMD => {
                mark_layout_minimized();
            }
            SC_RESTORE_CMD => {
                mark_layout_restoring();
            }
            _ => {}
        }
    }

    if msg == WM_SIZE && redraw_suppression::is_active() {
        redraw_suppression::defer_size();
        return LRESULT(0);
    }

    // Handle layout phase transitions for minimize/restore
    // NOTE: The freeze_layout() now happens in the UI layer (before minimize)
    // to capture current sidebar widths. Here we only handle phase transitions.
    if msg == WM_SIZE {
        let size_type = wparam.0;
        if size_type == SIZE_MINIMIZED {
            // Transition to Minimized phase
            // Note: freeze_layout() should be called by UI layer before this
            // to capture sidebar widths. If not yet frozen, do it now with defaults.
            mark_layout_minimized();
            return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        } else if size_type == SIZE_RESTORED || size_type == SIZE_MAXIMIZED {
            // Transition from Minimized to Restoring (not directly to Normal)
            // The UI layer must call try_unfreeze_layout() to complete transition
            mark_layout_restoring();
        }
    }

    if msg == WM_NCHITTEST {
        return hit_test::handle(hwnd, lparam);
    }

    if msg == WM_NCACTIVATE {
        // Preserve WM_NCACTIVATE propagation so winit/egui keep the correct
        // focused state, but ask the default handler to skip non-client repaint
        // on normal focus changes. Microsoft documents lParam = -1 for this.
        // Minimized windows should keep the original path.
        let nc_lparam = if unsafe { IsIconic(hwnd).as_bool() } {
            lparam
        } else {
            LPARAM(-1)
        };
        return unsafe { DefSubclassProc(hwnd, msg, wparam, nc_lparam) };
    }

    // Pass all other messages to default handler
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// RAII guard for borderless subclass.
///
/// Automatically removes subclass when dropped.
pub struct BorderlessSubclass {
    hwnd: HWND,
}

impl BorderlessSubclass {
    /// Create and install borderless subclass.
    ///
    /// Returns None if installation fails.
    pub fn new(hwnd: HWND) -> Option<Self> {
        if install_borderless_subclass(hwnd) {
            Some(Self { hwnd })
        } else {
            None
        }
    }
}

impl Drop for BorderlessSubclass {
    fn drop(&mut self) {
        remove_borderless_subclass(self.hwnd);
    }
}
