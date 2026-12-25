//! One local pipe per interactive user, Windows session and graphics backend.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    GetLastError, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, HANDLE,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_SHARE_NONE,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe,
    SetNamedPipeHandleState, PIPE_NOWAIT, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};

use crate::infrastructure::windows::{ipc_identity, OwnedHandle};
use crate::viewer_runtime::backend::GraphicsBackend;

const MAX_MESSAGE_BYTES: usize = 32 * 1024;
const PIPE_BUFFER_SIZE: u32 = MAX_MESSAGE_BYTES as u32 + 4;
// File read/write permissions minus FILE_CREATE_PIPE_INSTANCE.
const CLIENT_ACCESS: u32 = 0x0012_019b;
const TIMEOUT: Duration = Duration::from_secs(2);

pub(super) struct Endpoint {
    sid: String,
    session: u32,
    backend: GraphicsBackend,
}

impl Endpoint {
    pub(super) fn current(backend: GraphicsBackend) -> std::io::Result<Self> {
        let error = |code| std::io::Error::from_raw_os_error(code as i32);
        Ok(Self {
            sid: ipc_identity::current_user_sid().map_err(error)?,
            session: ipc_identity::session_id(std::process::id()).map_err(error)?,
            backend,
        })
    }

    pub(super) fn key(&self) -> String {
        format!("{}_{}_{}", self.sid, self.session, self.backend.key())
    }

    fn pipe_name(&self) -> String {
        format!(r"\\.\pipe\MTTFileManagerImageViewer_{}", self.key())
    }
}

pub(super) fn send_open_request(path: &Path, backend: GraphicsBackend) -> Result<bool, String> {
    let endpoint = Endpoint::current(backend).map_err(|e| e.to_string())?;
    send_to(&endpoint.pipe_name(), &endpoint, path)
}

fn send_to(name: &str, endpoint: &Endpoint, path: &Path) -> Result<bool, String> {
    let payload = path.to_string_lossy();
    if payload.is_empty() || payload.len() > MAX_MESSAGE_BYTES || payload.contains('\0') {
        return Err("Invalid viewer IPC path".into());
    }
    let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
    let deadline = Instant::now() + TIMEOUT;
    let mut delay = Duration::from_millis(20);
    loop {
        // SAFETY: the client only allows identification. Even a process that
        // already owns this pipe name cannot use our token for file access.
        let opened = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                CLIENT_ACCESS,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                None,
            )
        };
        match opened {
            Ok(handle) => {
                let pipe = OwnedHandle::new(handle).ok_or("Invalid viewer pipe")?;
                // Authenticate before sending even the length field.
                let _server =
                    ipc_identity::viewer_server(pipe.as_raw(), &endpoint.sid, endpoint.session)
                        .map_err(|code| format!("Viewer identity verification failed ({code})"))?;
                unsafe { SetNamedPipeHandleState(pipe.as_raw(), Some(&PIPE_NOWAIT), None, None) }
                    .map_err(|error| error.to_string())?;
                let mut frame = Vec::with_capacity(4 + payload.len());
                frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
                frame.extend_from_slice(payload.as_bytes());
                return write_all(pipe.as_raw(), &frame, deadline).map(|()| true);
            }
            Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return Ok(false),
            Err(error) if error.code() == ERROR_PIPE_BUSY.to_hresult() => {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Ok(false);
                }
                std::thread::sleep(delay.min(remaining));
                delay = (delay * 2).min(Duration::from_millis(500));
            }
            Err(error) => return Err(format!("Opening viewer pipe failed: {error}")),
        }
    }
}

pub(super) fn start_open_request_server(endpoint: &Endpoint) -> Receiver<PathBuf> {
    let (tx, rx) = mpsc::channel();
    // Bind before returning to minimize the single-instance startup race.
    let pipe = match create_pipe(&endpoint.pipe_name(), &endpoint.sid) {
        Ok(pipe) => pipe,
        Err(error) => {
            log::error!("[IMAGE-VIEWER] IPC server unavailable: {error}");
            return rx;
        }
    };
    let result = std::thread::Builder::new()
        .name("image-viewer-ipc".into())
        .spawn(move || {
            let handle = pipe.as_raw();
            loop {
                let connected = unsafe {
                    ConnectNamedPipe(handle, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED
                };
                if connected {
                    match read_message(handle, Instant::now() + TIMEOUT) {
                        Ok(path) => {
                            if tx.send(path).is_err() {
                                break;
                            }
                        }
                        Err(error) => log::warn!("[IMAGE-VIEWER] IPC request rejected: {error}"),
                    }
                }
                // Keep ownership of the original instance between connections.
                let _ = unsafe { DisconnectNamedPipe(handle) };
            }
        });
    if let Err(error) = result {
        log::error!("[IMAGE-VIEWER] Could not start IPC thread: {error}");
    }
    rx
}

fn create_pipe(name: &str, sid: &str) -> Result<OwnedHandle, String> {
    let name: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
    // Only the local process token's SID and SYSTEM. No client may create
    // additional server instances with its data-transfer permissions.
    let sddl: Vec<_> = format!("D:P(A;;0x{CLIENT_ACCESS:08x};;;{sid})(A;;GA;;;SY)\0")
        .encode_utf16()
        .collect();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: both strings are terminated and the security descriptor is kept
    // alive through pipe creation. Its allocation belongs to LocalFree.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .map_err(|e| e.to_string())?;
        let _allocation = ipc_identity::LocalAllocation(descriptor.0);
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: false.into(),
        };
        let handle = CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            PIPE_BUFFER_SIZE,
            PIPE_BUFFER_SIZE,
            0,
            Some(&security),
        );
        OwnedHandle::new(handle).ok_or_else(|| format!("CreateNamedPipeW: {:?}", GetLastError()))
    }
}

fn write_all(pipe: HANDLE, mut data: &[u8], deadline: Instant) -> Result<(), String> {
    while !data.is_empty() {
        if Instant::now() >= deadline {
            return Err("Viewer IPC write timed out".into());
        }
        let mut count = 0;
        unsafe { WriteFile(pipe, Some(data), Some(&mut count), None) }
            .map_err(|e| e.to_string())?;
        if count == 0 {
            std::thread::sleep(Duration::from_millis(2));
        } else {
            data = &data[count as usize..];
        }
    }
    Ok(())
}

fn read_message(pipe: HANDLE, deadline: Instant) -> Result<PathBuf, String> {
    let mut header = [0; 4];
    read_exact(pipe, &mut header, deadline)?;
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_MESSAGE_BYTES {
        return Err("Invalid viewer IPC message length".into());
    }
    let mut payload = vec![0; len];
    read_exact(pipe, &mut payload, deadline)?;
    if payload.contains(&0) {
        return Err("Viewer IPC path contains a NUL byte".into());
    }
    String::from_utf8(payload)
        .map(PathBuf::from)
        .map_err(|_| "Invalid UTF-8 path".into())
}

fn read_exact(pipe: HANDLE, mut data: &mut [u8], deadline: Instant) -> Result<(), String> {
    while !data.is_empty() {
        if Instant::now() >= deadline {
            return Err("Viewer IPC read timed out".into());
        }
        let mut available = 0;
        // This thread is the only reader. Never issue a blocking read for
        // more than the number of bytes already waiting in the pipe.
        unsafe { PeekNamedPipe(pipe, None, 0, None, Some(&mut available), None) }
            .map_err(|e| e.to_string())?;
        if available == 0 {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        let len = data.len().min(available as usize);
        let mut count = 0;
        unsafe { ReadFile(pipe, Some(&mut data[..len]), Some(&mut count), None) }
            .map_err(|e| e.to_string())?;
        if count == 0 {
            return Err("Viewer IPC connection closed".into());
        }
        data = &mut data[count as usize..];
    }
    Ok(())
}

#[cfg(test)]
mod tests;
