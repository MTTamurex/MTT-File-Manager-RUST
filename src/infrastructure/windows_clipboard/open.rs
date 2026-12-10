//! One clipboard open at a time inside the app.
//!
//! Windows lets every thread of a process have the clipboard open at once,
//! and the first thread to close it frees the data the others are still
//! reading (a pasted picture being copied out is cut off mid-copy). Every open
//! in the app goes through here, so threads take turns.

use clipboard_win::{Clipboard, SysResult};
use std::sync::{Mutex, MutexGuard};
use windows::Win32::Foundation::HWND;

static TURN: Mutex<()> = Mutex::new(());

/// The open clipboard; closed, then handed to the next thread, on drop.
pub struct OpenClipboard {
    // Fields drop in order: the clipboard closes before the turn is released.
    _clipboard: Clipboard,
    _turn: MutexGuard<'static, ()>,
}

fn take_turn() -> MutexGuard<'static, ()> {
    // A panic while open poisons nothing worth keeping: the guard is empty.
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Opens the clipboard with no owner window (reading, or text writes).
pub fn open(attempts: usize) -> SysResult<OpenClipboard> {
    let turn = take_turn();
    Ok(OpenClipboard {
        _clipboard: Clipboard::new_attempts(attempts)?,
        _turn: turn,
    })
}

/// Opens the clipboard for `owner`, which then owns what is written.
pub fn open_for(owner: HWND, attempts: usize) -> SysResult<OpenClipboard> {
    let turn = take_turn();
    Ok(OpenClipboard {
        _clipboard: Clipboard::new_attempts_for(owner.0, attempts)?,
        _turn: turn,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    #[ignore = "opens the real clipboard"]
    fn a_second_thread_waits_until_the_first_closes() {
        let first = open(10).expect("open the clipboard");
        let second_opened = Arc::new(AtomicBool::new(false));
        let flag = second_opened.clone();
        let second = std::thread::spawn(move || {
            let _clipboard = open(10).expect("open the clipboard");
            flag.store(true, Ordering::SeqCst);
        });
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!second_opened.load(Ordering::SeqCst));
        drop(first);
        second.join().unwrap();
        assert!(second_opened.load(Ordering::SeqCst));
    }
}
