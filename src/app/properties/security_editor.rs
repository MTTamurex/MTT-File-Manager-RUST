//! Edit… and Advanced on the Security tab: Windows' own Security page, run on
//! its own thread so the Properties window keeps drawing behind it.
use super::loader::{Shared, Waker};
use super::model::Load;
use crate::infrastructure::windows::file_properties::security::sheet::{self, SheetButton};
use crate::infrastructure::windows::ComScope;
use windows::Win32::Foundation::HWND;

pub fn open(shared: &Shared, waker: &Waker, press: SheetButton) {
    let (path, owner) = {
        let mut model = shared.lock();
        if model.editing_security {
            return;
        }
        let Some(path) = model.target.paths().into_iter().next() else {
            return;
        };
        model.editing_security = true;
        (path, model.native.hwnd)
    };
    let thread_shared = shared.clone();
    let waker = waker.clone();
    let spawned = std::thread::Builder::new()
        .name("properties-security-sheet".into())
        .spawn(move || {
            let _com = ComScope::sta();
            // The sheet is modal to the Properties window, which it disables.
            let owner = owner.map(|raw| HWND(raw as *mut _));
            let result = sheet::show(owner, &path, press);
            {
                let mut model = thread_shared.lock();
                model.editing_security = false;
                // What was applied shows once the tab reads the item again.
                model.security = Load::Idle;
                if let Err(error) = result {
                    model.error = Some(error);
                }
            }
            waker.wake();
        });
    if spawned.is_err() {
        shared.lock().editing_security = false;
    }
}
