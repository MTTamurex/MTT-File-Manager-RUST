//! Client processes already verified as the file manager.
//!
//! The image path and install directory of a running process cannot change,
//! and a held handle keeps its PID from being reused. So a process that
//! passed once is still the file manager for as long as it runs; its later
//! connections skip the inspection.

use std::collections::HashMap;
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

const MAX_VERIFIED_CLIENTS: usize = 16;

pub(super) struct ProcessHandle(HANDLE);

// SAFETY: a process handle may be waited on from any thread.
unsafe impl Send for ProcessHandle {}

impl Drop for ProcessHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl ProcessHandle {
    /// Open before inspecting the client, so the inspected PID keeps naming
    /// the same process.
    pub(super) fn open(pid: u32) -> Option<Self> {
        unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
            .ok()
            .map(Self)
    }

    fn is_running(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
}

#[derive(Default)]
struct VerifiedClients(HashMap<u32, ProcessHandle>);

impl VerifiedClients {
    fn contains(&self, pid: u32) -> bool {
        self.0.get(&pid).is_some_and(ProcessHandle::is_running)
    }

    fn insert(&mut self, pid: u32, process: ProcessHandle) {
        if !process.is_running() {
            return;
        }
        self.0.retain(|_, process| process.is_running());
        if self.0.len() >= MAX_VERIFIED_CLIENTS {
            self.0.clear();
        }
        self.0.insert(pid, process);
    }
}

static VERIFIED: Mutex<Option<VerifiedClients>> = Mutex::new(None);

pub(super) fn is_verified(pid: u32) -> bool {
    let verified = VERIFIED.lock().unwrap_or_else(|poison| poison.into_inner());
    verified
        .as_ref()
        .is_some_and(|verified| verified.contains(pid))
}

pub(super) fn remember(pid: u32, process: ProcessHandle) {
    let mut verified = VERIFIED.lock().unwrap_or_else(|poison| poison.into_inner());
    verified
        .get_or_insert_with(Default::default)
        .insert(pid, process);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_verified_process_is_recognized() {
        // A local set: the shared one must never trust the test process,
        // which other tests connect with as a foreign client.
        let mut verified = VerifiedClients::default();
        let pid = std::process::id();
        assert!(!verified.contains(pid));

        verified.insert(pid, ProcessHandle::open(pid).expect("open own process"));

        assert!(verified.contains(pid));
        assert!(!verified.contains(u32::MAX));
    }
}
