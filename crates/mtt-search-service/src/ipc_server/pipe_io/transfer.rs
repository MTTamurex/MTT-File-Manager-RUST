//! The server pipe is opened with FILE_FLAG_OVERLAPPED. In particular the
//! next request in a session usually hasn't been written when we start reading.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::Pipes::ConnectNamedPipe;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

pub(super) struct Transfer {
    pipe: HANDLE,
    event: OwnedHandle,
}

impl Transfer {
    pub(super) fn new(pipe: HANDLE) -> Result<Self, String> {
        // SAFETY: the new event has one owner and lives through all transfers.
        let event = unsafe { CreateEventW(None, true, false, None) }
            .map_err(|error| format!("CreateEventW failed: {error}"))?;
        Ok(Self {
            pipe,
            event: unsafe { OwnedHandle::from_raw_handle(event.0) },
        })
    }

    pub(super) fn connect(&self, shutdown: &AtomicBool) -> bool {
        let event = HANDLE(self.event.as_raw_handle());
        let mut op = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        let op: *mut OVERLAPPED = &mut op;
        match unsafe { ConnectNamedPipe(self.pipe, Some(op)) } {
            Ok(()) => return true,
            Err(error) if error.code() == ERROR_PIPE_CONNECTED.to_hresult() => return true,
            Err(error) if error.code() == ERROR_IO_PENDING.to_hresult() => {}
            Err(error) => {
                eprintln!("[IPC] ConnectNamedPipe failed: {error}");
                return false;
            }
        }
        while !shutdown.load(Ordering::Acquire) {
            match unsafe { WaitForSingleObject(event, 1000) } {
                WAIT_TIMEOUT => continue,
                WAIT_OBJECT_0 => {
                    // A cancelled accept also signals the event.
                    let mut bytes = 0;
                    return unsafe { GetOverlappedResult(self.pipe, op, &mut bytes, true) }.is_ok();
                }
                _ => break,
            }
        }
        self.cancel_and_drain(op);
        false
    }

    fn cancel_and_drain(&self, op: *const OVERLAPPED) {
        // Cancellation is asynchronous. Keep the event, OVERLAPPED and any
        // buffer alive until the operation (or a racing completion) finishes.
        let mut ignored = 0;
        unsafe {
            let _ = CancelIoEx(self.pipe, Some(op));
            let _ = GetOverlappedResult(self.pipe, op, &mut ignored, true);
        }
    }

    pub(super) fn read_exact(&self, mut buf: &mut [u8], deadline: Option<Instant>) -> Option<()> {
        while !buf.is_empty() {
            if deadline.is_some_and(|end| Instant::now() >= end) {
                return None;
            }
            let count = self
                .run(deadline, |op| unsafe {
                    ReadFile(self.pipe, Some(buf), None, Some(op))
                })
                .ok()?;
            if count == 0 {
                return None;
            }
            buf = buf.get_mut(count..)?;
        }
        Some(())
    }

    pub(super) fn write_all(&self, mut data: &[u8]) -> Result<(), String> {
        while !data.is_empty() {
            let count = self.run(None, |op| unsafe {
                WriteFile(self.pipe, Some(data), None, Some(op))
            })?;
            if count == 0 || count > data.len() {
                return Err("Pipe closed during write".into());
            }
            data = &data[count..];
        }
        Ok(())
    }

    fn run(
        &self,
        deadline: Option<Instant>,
        start: impl FnOnce(*mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> Result<usize, String> {
        let event = HANDLE(self.event.as_raw_handle());
        let mut op = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        let op: *mut OVERLAPPED = &mut op;
        let mut bytes = 0;
        if let Err(error) = start(op) {
            if error.code() != ERROR_IO_PENDING.to_hresult() {
                return Err(error.to_string());
            }
            if let Some(deadline) = deadline {
                let wait = deadline.saturating_duration_since(Instant::now());
                let millis = wait
                    .as_nanos()
                    .div_ceil(1_000_000)
                    .min(u128::from(u32::MAX - 1));
                if unsafe { WaitForSingleObject(event, millis as u32) } != WAIT_OBJECT_0 {
                    self.cancel_and_drain(op);
                    return Err("Pipe request deadline expired".into());
                }
            }
        }
        // The connection watchdog can cancel any outstanding operation.
        unsafe { GetOverlappedResult(self.pipe, op, &mut bytes, true) }
            .map_err(|error| error.to_string())?;
        Ok(bytes as usize)
    }
}
