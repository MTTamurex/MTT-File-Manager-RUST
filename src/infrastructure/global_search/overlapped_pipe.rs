//! A service connection whose reads wait on an event. A response wakes the
//! reader as soon as it arrives, instead of at the next ~15 ms timer tick of
//! a sleep-and-peek loop, which set a floor of 15–31 ms on every folder size.
//! Waits are cut into short slices so a cancellation or the deadline is still
//! noticed promptly.

use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_NO_DATA,
    ERROR_PIPE_NOT_CONNECTED, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use super::pipe_budget::PipeBudget;

pub(super) struct OverlappedPipe {
    pipe: HANDLE,
    /// Manual-reset event signalled when the current transfer completes.
    event: HANDLE,
}

impl Drop for OverlappedPipe {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.pipe);
            let _ = CloseHandle(self.event);
        }
    }
}

/// A cancellation probe can unwind while Windows still owns the buffer.
/// Drain the pending I/O before unwinding past the caller's OVERLAPPED.
struct Pending<'a> {
    pipe: &'a OverlappedPipe,
    op: *const OVERLAPPED,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if !self.op.is_null() {
            let mut ignored = 0;
            unsafe {
                let _ = CancelIoEx(self.pipe.pipe, Some(self.op));
                let _ = GetOverlappedResult(self.pipe.pipe, self.op, &mut ignored, true);
            }
        }
    }
}

/// A disconnected cached pipe is eligible for one fresh connection. Protocol,
/// timeout and cancellation errors must go straight back to the worker.
#[derive(Debug)]
pub(super) enum PipeError {
    Disconnected(String),
    Other(String),
}

impl PipeError {
    fn transfer(operation: &str, error: windows::core::Error) -> Self {
        let message = format!("{operation} failed: {error}");
        if [ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED]
            .iter()
            .any(|code| error.code() == code.to_hresult())
        {
            Self::Disconnected(message)
        } else {
            Self::Other(message)
        }
    }
}

impl From<String> for PipeError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl From<PipeError> for String {
    fn from(error: PipeError) -> String {
        match error {
            PipeError::Disconnected(message) | PipeError::Other(message) => message,
        }
    }
}

impl OverlappedPipe {
    /// Connects to the verified search service.
    pub(super) fn open(budget: &PipeBudget<'_>) -> Result<Self, String> {
        Self::from_handle(super::open_pipe_with(FILE_FLAG_OVERLAPPED.0, Some(budget))?)
    }

    /// Takes ownership of `pipe`, which was opened with `FILE_FLAG_OVERLAPPED`.
    fn from_handle(pipe: HANDLE) -> Result<Self, String> {
        match unsafe { CreateEventW(None, true, false, None) } {
            Ok(event) => Ok(Self { pipe, event }),
            Err(error) => {
                unsafe {
                    let _ = CloseHandle(pipe);
                }
                Err(format!("CreateEventW failed: {error}"))
            }
        }
    }

    pub(super) fn write_all(&self, data: &[u8], budget: &PipeBudget<'_>) -> Result<(), PipeError> {
        let mut offset = 0usize;
        while offset < data.len() {
            budget.check()?;
            let chunk = &data[offset..];
            let mut overlapped = self.overlapped();
            // Only this pointer is used while the transfer is pending.
            let overlapped: *mut OVERLAPPED = &mut overlapped;
            let started = unsafe { WriteFile(self.pipe, Some(chunk), None, Some(overlapped)) };
            let written = self.complete(started, overlapped, budget, "WriteFile")? as usize;
            if written == 0 {
                return Err(PipeError::Disconnected("Pipe closed during write".into()));
            }
            if written > chunk.len() {
                return Err(PipeError::Other(
                    "WriteFile wrote beyond buffer bounds".into(),
                ));
            }
            offset += written;
        }
        Ok(())
    }

    /// Read one message. Buffered bytes and pending reads share the deadline.
    pub(super) fn read_message<T: for<'de> serde::Deserialize<'de>>(
        &self,
        budget: &PipeBudget<'_>,
        max_payload_bytes: usize,
    ) -> Result<T, PipeError> {
        let mut len_buf = [0u8; 4];
        self.read_exact(&mut len_buf, budget)?;
        let payload_len = u32::from_le_bytes(len_buf) as usize;
        if payload_len == 0 || payload_len > max_payload_bytes {
            return Err(PipeError::Other(format!(
                "Invalid payload length: {} (max {})",
                payload_len, max_payload_bytes
            )));
        }
        let mut payload = vec![0u8; payload_len];
        self.read_exact(&mut payload, budget)?;
        budget.check()?;
        Ok(mtt_search_protocol::decode_message(&payload)?)
    }

    fn read_exact(&self, buf: &mut [u8], budget: &PipeBudget<'_>) -> Result<(), PipeError> {
        let mut offset = 0usize;
        while offset < buf.len() {
            budget.check()?;
            let chunk = &mut buf[offset..];
            let capacity = chunk.len();
            let mut overlapped = self.overlapped();
            // Only this pointer is used while the transfer is pending.
            let overlapped: *mut OVERLAPPED = &mut overlapped;
            let started = unsafe { ReadFile(self.pipe, Some(chunk), None, Some(overlapped)) };
            match self.complete(started, overlapped, budget, "ReadFile")? {
                0 => return Err(PipeError::Disconnected("Pipe closed during read".into())),
                read if read as usize > capacity => {
                    return Err(PipeError::Other(
                        "ReadFile read beyond buffer bounds".into(),
                    ));
                }
                read => offset += read as usize,
            }
        }
        Ok(())
    }

    fn overlapped(&self) -> OVERLAPPED {
        OVERLAPPED {
            hEvent: self.event,
            ..Default::default()
        }
    }

    /// Waits for the transfer `started` with `overlapped`. On cancellation
    /// or timeout the transfer is cancelled and awaited: the kernel may
    /// write into the caller's buffer until it completes. The kernel also
    /// writes to `*overlapped` while the transfer is pending, so it is only
    /// ever reached through this pointer, never through a reference.
    fn complete(
        &self,
        started: windows::core::Result<()>,
        overlapped: *const OVERLAPPED,
        budget: &PipeBudget<'_>,
        operation: &str,
    ) -> Result<u32, PipeError> {
        let pending = match started {
            Ok(()) => false,
            Err(error) if error.code() == ERROR_IO_PENDING.to_hresult() => true,
            // Completed with part of a message: reported below.
            Err(error) if error.code() == ERROR_MORE_DATA.to_hresult() => false,
            Err(error) => return Err(PipeError::transfer(operation, error)),
        };
        if pending {
            let mut guard = Pending {
                pipe: self,
                op: overlapped,
            };
            loop {
                let slice = budget.wait_ms()?;
                let waited = unsafe { WaitForSingleObject(self.event, slice) };
                if waited == WAIT_OBJECT_0 {
                    guard.op = std::ptr::null();
                    break;
                }
                if waited != WAIT_TIMEOUT {
                    return Err(PipeError::Other(format!("{operation} wait failed")));
                }
            }
        }
        let mut transferred = 0u32;
        match unsafe { GetOverlappedResult(self.pipe, overlapped, &mut transferred, false) } {
            Ok(()) => Ok(transferred),
            // A message-mode pipe with more data than the buffer: the rest
            // is read by the next call.
            Err(error) if error.code() == ERROR_MORE_DATA.to_hresult() => Ok(transferred),
            Err(error) => Err(PipeError::transfer(operation, error)),
        }
    }
}

#[cfg(test)]
pub(super) mod fixture;

#[cfg(test)]
mod tests {
    use super::fixture::connect;
    use super::*;
    use mtt_search_protocol::{encode_message, SearchResponse};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const TIMEOUT: Duration = Duration::from_secs(5);

    fn server_write(server: HANDLE, data: &[u8]) {
        let mut written = 0u32;
        unsafe { WriteFile(server, Some(data), Some(&mut written), None) }.unwrap();
        assert_eq!(written as usize, data.len());
    }

    #[test]
    fn a_response_written_later_is_read_without_polling() {
        let connection = connect();
        let server = connection.server().0 as usize;
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            let message = encode_message(&SearchResponse::Pong).unwrap();
            server_write(HANDLE(server as *mut _), &message);
        });
        let response: SearchResponse = connection
            .client
            .read_message(&PipeBudget::new(TIMEOUT, &|| false), 1024)
            .unwrap();
        assert!(matches!(response, SearchResponse::Pong));
        writer.join().unwrap();
    }

    #[test]
    fn a_request_reaches_the_server() {
        let connection = connect();
        let message = encode_message(&SearchResponse::Pong).unwrap();
        connection
            .client
            .write_all(&message, &PipeBudget::new(TIMEOUT, &|| false))
            .unwrap();
        let mut received = vec![0u8; message.len()];
        let mut read = 0u32;
        unsafe {
            ReadFile(
                connection.server(),
                Some(&mut received),
                Some(&mut read),
                None,
            )
        }
        .unwrap();
        assert_eq!(&received[..read as usize], &message[..]);
    }

    #[test]
    fn cancellation_stops_a_pending_read() {
        let connection = connect();
        let cancel = Arc::new(AtomicBool::new(false));
        let setter = Arc::clone(&cancel);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            setter.store(true, Ordering::Release);
        });
        let started = Instant::now();
        let error = connection
            .client
            .read_message::<SearchResponse>(
                &PipeBudget::new(TIMEOUT, &|| cancel.load(Ordering::Acquire)),
                1024,
            )
            .unwrap_err();
        assert_eq!(String::from(error), "cancelled");
        assert!(started.elapsed() < TIMEOUT);
    }

    #[test]
    fn a_silent_server_times_out_as_a_service_timeout() {
        let connection = connect();
        let error = connection
            .client
            .read_message::<SearchResponse>(
                &PipeBudget::new(Duration::from_millis(100), &|| false),
                1024,
            )
            .unwrap_err();
        assert!(
            matches!(error, PipeError::Other(message) if message.starts_with("Search service timeout"))
        );
    }

    #[test]
    fn a_closed_server_fails_the_read() {
        let connection = connect();
        unsafe {
            let _ = windows::Win32::System::Pipes::DisconnectNamedPipe(connection.server());
        }
        assert!(connection
            .client
            .read_message::<SearchResponse>(&PipeBudget::new(TIMEOUT, &|| false), 1024)
            .is_err());
    }

    #[test]
    fn expired_io_does_not_consume_a_buffered_reply_or_write_a_request() {
        let connection = connect();
        let message = encode_message(&SearchResponse::Pong).unwrap();
        server_write(connection.server(), &message);
        let expired = PipeBudget::new(Duration::ZERO, &|| false);
        assert!(connection.client.write_all(&message, &expired).is_err());
        assert!(connection
            .client
            .read_message::<SearchResponse>(&expired, 1024)
            .is_err());
        assert!(matches!(
            connection
                .client
                .read_message(&PipeBudget::new(TIMEOUT, &|| false), 1024),
            Ok(SearchResponse::Pong)
        ));
        let mut available = 0;
        unsafe {
            windows::Win32::System::Pipes::PeekNamedPipe(
                connection.server(),
                None,
                0,
                None,
                Some(&mut available),
                None,
            )
            .unwrap();
        }
        assert_eq!(available, 0);
    }

    #[test]
    fn unwinding_a_cancellation_probe_drains_the_pending_read() {
        let connection = connect();
        let result = std::panic::catch_unwind(|| {
            let started = std::cell::Cell::new(false);
            let probe = || {
                assert!(!started.replace(true), "synthetic cancellation probe panic");
                false
            };
            let _ = connection
                .client
                .read_message::<SearchResponse>(&PipeBudget::new(TIMEOUT, &probe), 1024);
        });
        assert!(result.is_err());
        server_write(
            connection.server(),
            &encode_message(&SearchResponse::Pong).unwrap(),
        );
        assert!(matches!(
            connection
                .client
                .read_message(&PipeBudget::new(TIMEOUT, &|| false), 1024),
            Ok(SearchResponse::Pong)
        ));
    }
}
