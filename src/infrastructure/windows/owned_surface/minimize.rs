//! Keeps a surface alive while its owner is minimized.
//!
//! Windows hides owned popups when their owner is minimized. Hidden, the video
//! loses its picture and stays black after the restore until mpv presents
//! again. Instead of hiding, the surface is hosted as a child of the owner: it
//! stays visible inside the minimized owner, as the child host always did, and
//! shows its last frame as soon as the owner is restored. The settle timer of
//! the size transitions returns it to a popup once the owner is back.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, WM_NCDESTROY, WM_SHOWWINDOW,
};

use super::{follow, followers, reparent, transition, with_follower};

const SUBCLASS_ID: usize = 0x4D54_4D4E;
/// `WM_SHOWWINDOW` lParam: the owner is being minimized.
const SW_PARENTCLOSING: isize = 1;

/// Watches `hwnd` for its owner's minimize. Installing again is a no-op.
pub(super) fn watch(hwnd: HWND) {
    let _ = unsafe { SetWindowSubclass(hwnd, Some(surface_proc), SUBCLASS_ID, 0) };
}

extern "system" fn surface_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_SHOWWINDOW && wparam.0 == 0 && lparam.0 == SW_PARENTCLOSING && host_as_child(hwnd)
    {
        // Not passed on: the default handling is what hides the popup.
        return LRESULT(0);
    }
    if msg == WM_NCDESTROY {
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(surface_proc), SUBCLASS_ID) };
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn host_as_child(hwnd: HWND) -> bool {
    let key = hwnd.0 as isize;
    let Some(follower) = followers().iter().find(|f| f.hwnd == key).cloned() else {
        return false;
    };
    let Some(layout) = follower.layout else {
        return false;
    };
    let owner = HWND(follower.owner as _);
    if follower.child || !reparent::to_child(hwnd, owner) {
        return follower.child;
    }
    with_follower(hwnd, |f| {
        f.child = true;
        f.applied_bounds = None;
    });
    follow(hwnd);
    // `follow` skips an owner that already counts as minimized: the last
    // layout is still right for the client area the owner will come back to.
    let placed = followers()
        .iter()
        .any(|f| f.hwnd == key && f.applied_bounds.is_some());
    if !placed {
        let ((x, y), (width, height)) = (layout.position, layout.size);
        let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        let _ = unsafe { SetWindowPos(hwnd, None, x, y, width, height, flags) };
    }
    transition::schedule_end_size_transition(owner);
    true
}
