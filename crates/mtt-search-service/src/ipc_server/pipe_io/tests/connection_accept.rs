use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};

use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_NOT_FOUND, HANDLE};
use windows::Win32::System::IO::CancelIoEx;

use super::super::{create_pipe_named, wait_for_client};
use super::fixture::unique_name;

#[test]
fn a_cancelled_accept_is_not_reported_as_a_connected_client() {
    for cancel in [false, true] {
        let name = unique_name();
        let pipe = create_pipe_named(&name, true).unwrap();
        let server = unsafe { OwnedHandle::from_raw_handle(pipe.0) };
        let shutdown = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| wait_for_client(HANDLE(server.as_raw_handle()), &shutdown));
            if cancel {
                // A new pipe is already available to WaitNamedPipe before
                // the worker starts its accept. Wait for the actual I/O.
                let deadline = Instant::now() + Duration::from_secs(2);
                while let Err(error) = unsafe { CancelIoEx(pipe, None) } {
                    if error.code() == ERROR_NOT_FOUND.to_hresult() && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    shutdown.store(true, Ordering::Release);
                    panic!("could not cancel pending accept: {error}");
                }
                assert!(!worker.join().unwrap());
            } else {
                let client = OpenOptions::new()
                    .access_mode(mtt_search_protocol::PIPE_CLIENT_ACCESS)
                    .open(&name);
                if client.is_err() {
                    shutdown.store(true, Ordering::Release);
                }
                let _client = client.unwrap();
                assert!(worker.join().unwrap());
            }
        });
    }
}

#[test]
fn shutdown_cancels_the_pending_accept_before_releasing_its_event() {
    let pipe = create_pipe_named(&unique_name(), true).unwrap();
    let _server = unsafe { OwnedHandle::from_raw_handle(pipe.0) };
    assert!(!wait_for_client(pipe, &AtomicBool::new(true)));
}
