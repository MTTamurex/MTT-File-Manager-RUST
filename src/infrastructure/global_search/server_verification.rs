//! Pipe server verification, done once per server process.
//!
//! Verifying the server queries the Service Control Manager and inspects the
//! process on every connection. A handle opened to the server *before* it is
//! verified keeps its PID from being reused, so while that process runs, a
//! later connection to the same PID reaches the same verified process.
//! Without such a handle (access denied) every connection is verified again.

use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

struct ProcessHandle(HANDLE);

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
    fn open(pid: u32) -> Option<Self> {
        unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
            .ok()
            .map(Self)
    }

    fn is_running(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
    }
}

struct VerifiedServer {
    pid: u32,
    process: ProcessHandle,
}

static VERIFIED: Mutex<Option<VerifiedServer>> = Mutex::new(None);

fn server_pid(pipe: HANDLE) -> Option<u32> {
    let mut pid = 0;
    unsafe { GetNamedPipeServerProcessId(pipe, &mut pid) }.ok()?;
    (pid != 0).then_some(pid)
}

/// Accept the connection when its server is the process verified before,
/// otherwise run `verify` and remember the server when it passes.
pub(super) fn verify_cached(
    pipe: HANDLE,
    verify: impl FnOnce(HANDLE) -> Result<(), String>,
) -> Result<(), String> {
    let pid = server_pid(pipe);
    {
        let verified = VERIFIED.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(server) = verified.as_ref() {
            if Some(server.pid) == pid && server.process.is_running() {
                return Ok(());
            }
        }
    }

    // Opened before verifying, so the verified PID cannot change identity.
    let process = pid.and_then(ProcessHandle::open);
    verify(pipe)?;
    let mut verified = VERIFIED.lock().unwrap_or_else(|poison| poison.into_inner());
    *verified = pid
        .zip(process)
        .filter(|(_, process)| process.is_running())
        .map(|(pid, process)| VerifiedServer { pid, process });
    Ok(())
}
