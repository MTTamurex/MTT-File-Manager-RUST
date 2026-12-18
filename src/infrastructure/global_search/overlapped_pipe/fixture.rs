//! A synchronous test server and an overlapped client on a unique local pipe.

use std::fs::File;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};

use super::OverlappedPipe;

pub(in crate::infrastructure::global_search) struct Connection {
    pub server: File,
    pub client: OverlappedPipe,
}

impl Connection {
    pub(super) fn server(&self) -> HANDLE {
        HANDLE(self.server.as_raw_handle())
    }
}

pub(in crate::infrastructure::global_search) fn connect() -> Connection {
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
        let server = File::from_raw_handle(server.0);
        let client = CreateFileW(
            PCWSTR(wide.as_ptr()),
            mtt_search_protocol::PIPE_CLIENT_ACCESS,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            None,
        )
        .unwrap();
        let _ = ConnectNamedPipe(HANDLE(server.as_raw_handle()), None);
        Connection {
            server,
            client: OverlappedPipe::from_handle(client).unwrap(),
        }
    }
}
