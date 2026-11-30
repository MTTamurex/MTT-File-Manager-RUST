use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
};

#[inline]
pub fn is_foreground_window(hwnd: HWND) -> bool {
    let foreground = unsafe { GetForegroundWindow() };
    !foreground.is_invalid() && foreground == hwnd
}

#[inline]
pub fn is_window_minimized(hwnd: HWND) -> bool {
    !hwnd.is_invalid() && unsafe { IsIconic(hwnd).as_bool() }
}

/// True unless another process owns the foreground window. Focus may be
/// reclaimed from this process's own dialogs (or from no foreground window),
/// never from an application the user switched to.
pub fn may_reclaim_foreground() -> bool {
    let foreground = unsafe { GetForegroundWindow() };
    let owner = (!foreground.is_invalid()).then(|| {
        let mut process_id = 0;
        unsafe { GetWindowThreadProcessId(foreground, Some(&mut process_id)) };
        process_id
    });
    reclaim_allowed(owner, unsafe { GetCurrentProcessId() })
}

fn reclaim_allowed(foreground_owner: Option<u32>, current_process: u32) -> bool {
    match foreground_owner {
        None | Some(0) => true,
        Some(owner) => owner == current_process,
    }
}

#[cfg(test)]
mod tests {
    use super::reclaim_allowed;

    #[test]
    fn focus_is_reclaimed_only_from_this_process_or_no_foreground_window() {
        assert!(reclaim_allowed(None, 42));
        assert!(reclaim_allowed(Some(0), 42));
        assert!(reclaim_allowed(Some(42), 42));
        assert!(!reclaim_allowed(Some(7), 42));
    }
}
