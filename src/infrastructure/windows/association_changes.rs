//! Shell file-association change notifications (`SHCNE_ASSOCCHANGED`).
//!
//! Changing a type's default app (from Windows Settings, the "Open with"
//! dialog or an app's own association option) changes the icon the Shell
//! returns for that extension. Extension icons are cached for the session,
//! so they are dropped whenever an association changes.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::UI::Shell::{
    SHCNRF_NewDelivery, SHCNRF_ShellLevel, SHChangeNotification_Lock, SHChangeNotification_Unlock,
    SHChangeNotifyDeregister, SHChangeNotifyEntry, SHChangeNotifyRegister, SHCNE_ASSOCCHANGED,
};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

pub(crate) const CHANGE_MESSAGE: u32 = WM_APP + 0x3A3;

static REGISTRATION_ID: AtomicU32 = AtomicU32::new(0);
static CHANGE_PENDING: AtomicBool = AtomicBool::new(false);
/// Bumped on every association change; icon workers drop their shared
/// extension cache when it moves.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn register(hwnd: HWND) -> windows::core::Result<()> {
    if REGISTRATION_ID.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    // Association changes are global events: they reach a registration
    // whatever folder it watches, so no folder is given.
    let entry = SHChangeNotifyEntry {
        pidl: std::ptr::null_mut(),
        fRecursive: windows::core::BOOL(1),
    };
    let registration_id = unsafe {
        SHChangeNotifyRegister(
            hwnd,
            SHCNRF_ShellLevel | SHCNRF_NewDelivery,
            SHCNE_ASSOCCHANGED.0 as i32,
            CHANGE_MESSAGE,
            1,
            &entry,
        )
    };
    if registration_id == 0 {
        return Err(windows::core::Error::from_thread());
    }
    if REGISTRATION_ID
        .compare_exchange(0, registration_id, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        unsafe {
            let _ = SHChangeNotifyDeregister(registration_id);
        }
    }
    Ok(())
}

pub(crate) fn handle_change_message(wparam: WPARAM, lparam: LPARAM) {
    let mut event = 0;
    unsafe {
        // NewDelivery passes the shared-memory handle in wParam and its
        // owning process ID in lParam.
        let lock = SHChangeNotification_Lock(
            HANDLE(wparam.0 as *mut _),
            lparam.0 as u32,
            None,
            Some(&mut event),
        );
        if lock.0.is_null() {
            return;
        }
        let _ = SHChangeNotification_Unlock(lock);
    }
    if event as u32 & SHCNE_ASSOCCHANGED.0 == 0 {
        return;
    }
    mark_changed();
}

fn mark_changed() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    CHANGE_PENDING.store(true, Ordering::Release);
    super::device_change::request_ui_repaint();
}

/// True once per batch of association changes since the last call.
pub(crate) fn take_change() -> bool {
    CHANGE_PENDING.swap(false, Ordering::AcqRel)
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

pub(crate) fn unregister() {
    let registration_id = REGISTRATION_ID.swap(0, Ordering::AcqRel);
    if registration_id != 0 {
        unsafe {
            let _ = SHChangeNotifyDeregister(registration_id);
        }
    }
}
