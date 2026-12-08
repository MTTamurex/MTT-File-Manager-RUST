//! A service connection whose reads wait on an event. A response wakes the
//! reader as soon as it arrives, instead of at the next ~15 ms timer tick of
//! a sleep-and-peek loop, which set a floor of 15–31 ms on every folder size.
//! Waits are cut into short slices so a cancellation or the deadline is still
//! noticed promptly.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_MORE_DATA, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// How often a wait checks for cancellation and its deadline.
const WAIT_SLICE: Duration = Duration::from_millis(50);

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

enum Transfer {
    Done(u32),
    Cancelled,
}

impl OverlappedPipe {
    /// Connects to the verified search service.
    pub(super) fn open() -> Result<Self, String> {
        Self::from_handle(super::open_pipe_with(FILE_FLAG_OVERLAPPED.0)?)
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

    /// Writes `data`; the error `"cancelled"` when `is_cancelled` returned
    /// true while the service was not reading.
    pub(super) fn write_all(
        &self,
        data: &[u8],
        timeout: Duration,
        is_cancelled: &impl Fn() -> bool,
    ) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut offset = 0usize;
        while offset < data.len() {
            let chunk = &data[offset..];
            let mut overlapped = self.overlapped();
            // Only this pointer is used while the transfer is pending.
            let overlapped: *mut OVERLAPPED = &mut overlapped;
            let started = unsafe { WriteFile(self.pipe, Some(chunk), None, Some(overlapped)) };
            let written = match self.complete(
                started,
                overlapped,
                deadline,
                timeout,
                is_cancelled,
                "WriteFile",
            )? {
                Transfer::Done(written) => written as usize,
                Transfer::Cancelled => return Err("cancelled".into()),
            };
            if written == 0 {
                return Err("Pipe closed during write".into());
            }
            if written > chunk.len() {
                return Err("WriteFile wrote beyond buffer bounds".into());
            }
            offset += written;
        }
        Ok(())
    }

    /// Reads one length-prefixed message, or `None` when `is_cancelled`
    /// returned true first. `timeout` applies to the prefix and the payload.
    pub(super) fn read_message<T: for<'de> serde::Deserialize<'de>>(
        &self,
        timeout: Duration,
        max_payload_bytes: usize,
        is_cancelled: &impl Fn() -> bool,
    ) -> Result<Option<T>, String> {
        let mut len_buf = [0u8; 4];
        if !self.read_exact(&mut len_buf, timeout, is_cancelled)? {
            return Ok(None);
        }
        let payload_len = u32::from_le_bytes(len_buf) as usize;
        if payload_len == 0 || payload_len > max_payload_bytes {
            return Err(format!(
                "Invalid payload length: {} (max {})",
                payload_len, max_payload_bytes
            ));
        }
        let mut payload = vec![0u8; payload_len];
        if !self.read_exact(&mut payload, timeout, is_cancelled)? {
            return Ok(None);
        }
        mtt_search_protocol::decode_message(&payload).map(Some)
    }

    /// Fills `buf`; `false` when `is_cancelled` returned true first.
    fn read_exact(
        &self,
        buf: &mut [u8],
        timeout: Duration,
        is_cancelled: &impl Fn() -> bool,
    ) -> Result<bool, String> {
        let deadline = Instant::now() + timeout;
        let mut offset = 0usize;
        while offset < buf.len() {
            if is_cancelled() {
                return Ok(false);
            }
            let chunk = &mut buf[offset..];
            let capacity = chunk.len();
            let mut overlapped = self.overlapped();
            // Only this pointer is used while the transfer is pending.
            let overlapped: *mut OVERLAPPED = &mut overlapped;
            let started = unsafe { ReadFile(self.pipe, Some(chunk), None, Some(overlapped)) };
            match self.complete(
                started,
                overlapped,
                deadline,
                timeout,
                is_cancelled,
                "ReadFile",
            )? {
                Transfer::Cancelled => return Ok(false),
                Transfer::Done(0) => return Err("Pipe closed during read".into()),
                Transfer::Done(read) if read as usize > capacity => {
                    return Err("ReadFile read beyond buffer bounds".into());
                }
                Transfer::Done(read) => offset += read as usize,
            }
        }
        Ok(true)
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
        deadline: Instant,
        timeout: Duration,
        is_cancelled: &impl Fn() -> bool,
        operation: &str,
    ) -> Result<Transfer, String> {
        let pending = match started {
            Ok(()) => false,
            Err(error) if error.code() == ERROR_IO_PENDING.to_hresult() => true,
            // Completed with part of a message: reported below.
            Err(error) if error.code() == ERROR_MORE_DATA.to_hresult() => false,
            Err(error) => return Err(format!("{operation} failed: {error}")),
        };
        if pending {
            loop {
                let cancelled = is_cancelled();
                let now = Instant::now();
                if cancelled || now >= deadline {
                    self.abandon(overlapped);
                    return if cancelled {
                        Ok(Transfer::Cancelled)
                    } else {
                        Err(format!(
                            "Search service timeout waiting response ({}ms)",
                            timeout.as_millis()
                        ))
                    };
                }
                let slice = deadline.saturating_duration_since(now).min(WAIT_SLICE);
                let waited = unsafe { WaitForSingleObject(self.event, slice.as_millis() as u32) };
                if waited == WAIT_OBJECT_0 {
                    break;
                }
                if waited != WAIT_TIMEOUT {
                    self.abandon(overlapped);
                    return Err(format!("{operation} wait failed"));
                }
            }
        }
        let mut transferred = 0u32;
        match unsafe { GetOverlappedResult(self.pipe, overlapped, &mut transferred, false) } {
            Ok(()) => Ok(Transfer::Done(transferred)),
            // A message-mode pipe with more data than the buffer: the rest
            // is read by the next call.
            Err(error) if error.code() == ERROR_MORE_DATA.to_hresult() => {
                Ok(Transfer::Done(transferred))
            }
            Err(error) => Err(format!("{operation} failed: {error}")),
        }
    }

    fn abandon(&self, overlapped: *const OVERLAPPED) {
        let mut transferred = 0u32;
        unsafe {
            let _ = CancelIoEx(self.pipe, Some(overlapped));
            let _ = GetOverlappedResult(self.pipe, overlapped, &mut transferred, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mtt_search_protocol::{encode_message, SearchResponse};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    const TIMEOUT: Duration = Duration::from_secs(5);

    /// A synchronous test server and an overlapped client on a pipe whose
    /// name is unique to this test.
    struct Connection {
        server: HANDLE,
        client: OverlappedPipe,
    }

    impl Drop for Connection {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.server);
            }
        }
    }

    fn connect() -> Connection {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            r"\\.\pipe\mtt-overlapped-pipe-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let server = CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                None,
            );
            assert!(!server.is_invalid());
            let client = CreateFileW(
                PCWSTR(wide.as_ptr()),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                None,
            )
            .unwrap();
            // The client is already connected: this reports it.
            let _ = ConnectNamedPipe(server, None);
            Connection {
                server,
                client: OverlappedPipe::from_handle(client).unwrap(),
            }
        }
    }

    fn server_write(server: HANDLE, data: &[u8]) {
        let mut written = 0u32;
        unsafe { WriteFile(server, Some(data), Some(&mut written), None) }.unwrap();
        assert_eq!(written as usize, data.len());
    }

    #[test]
    fn a_response_written_later_is_read_without_polling() {
        let connection = connect();
        let server = connection.server.0 as usize;
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            let message = encode_message(&SearchResponse::Pong).unwrap();
            server_write(HANDLE(server as *mut _), &message);
        });
        let response: Option<SearchResponse> = connection
            .client
            .read_message(TIMEOUT, 1024, &|| false)
            .unwrap();
        assert!(matches!(response, Some(SearchResponse::Pong)));
        writer.join().unwrap();
    }

    #[test]
    fn a_request_reaches_the_server() {
        let connection = connect();
        let message = encode_message(&SearchResponse::Pong).unwrap();
        connection
            .client
            .write_all(&message, TIMEOUT, &|| false)
            .unwrap();
        let mut received = vec![0u8; message.len()];
        let mut read = 0u32;
        unsafe {
            ReadFile(
                connection.server,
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
        let response: Option<SearchResponse> = connection
            .client
            .read_message(TIMEOUT, 1024, &|| cancel.load(Ordering::Acquire))
            .unwrap();
        assert!(response.is_none());
        assert!(started.elapsed() < TIMEOUT);
    }

    #[test]
    fn a_silent_server_times_out_as_a_service_timeout() {
        let connection = connect();
        let error = connection
            .client
            .read_message::<SearchResponse>(Duration::from_millis(100), 1024, &|| false)
            .unwrap_err();
        assert!(error.starts_with("Search service timeout"), "{error}");
    }

    #[test]
    fn a_closed_server_fails_the_read() {
        let connection = connect();
        unsafe {
            let _ = windows::Win32::System::Pipes::DisconnectNamedPipe(connection.server);
        }
        assert!(connection
            .client
            .read_message::<SearchResponse>(TIMEOUT, 1024, &|| false)
            .is_err());
    }
}
