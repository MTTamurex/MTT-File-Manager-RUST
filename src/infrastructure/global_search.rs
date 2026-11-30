//! Client for communicating with the MTT Search Service via Named Pipes.

use mtt_search_protocol::*;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_SHARE_NONE, OPEN_EXISTING,
};
use windows::Win32::System::Pipes::{
    GetNamedPipeServerProcessId, GetNamedPipeServerSessionId, PeekNamedPipe,
};

const SEARCH_PIPE_IO_TIMEOUT_MS: u64 = 8_000;
const CONTROL_PIPE_IO_TIMEOUT_MS: u64 = 5_000;
// The service owns a 19-second safety timeout. Keep the client alive long
// enough to receive that result instead of starting another query too early.
const DRIVE_HEALTH_PIPE_IO_TIMEOUT_MS: u64 = 22_000;
const PIPE_POLL_INTERVAL_MS: u64 = 15;

pub struct SearchPage {
    pub items: Vec<SearchResultItem>,
    pub has_more: bool,
    pub total_matches: Option<u32>,
}

/// Send a search query to the service and return results.
pub fn search(
    query: &str,
    offset: u32,
    limit: u32,
    is_cancelled: impl Fn() -> bool,
) -> Result<Option<SearchPage>, String> {
    if is_cancelled() {
        return Ok(None);
    }
    let pipe = open_pipe()?;

    let result = (|| {
        if is_cancelled() {
            return Ok(None);
        }
        let request = SearchRequest::Query {
            text: query.to_string(),
            offset,
            limit,
        };
        write_message(pipe, &request)?;
        let Some(response) = read_response_cancellable::<SearchResponse, _>(
            pipe,
            SEARCH_PIPE_IO_TIMEOUT_MS,
            SEARCH_PIPE_IO_TIMEOUT_MS,
            DEFAULT_MAX_RESPONSE_PAYLOAD,
            &is_cancelled,
        )?
        else {
            return Ok(None);
        };
        response.validate()?;

        match response {
            SearchResponse::Results {
                items,
                has_more,
                total_matches,
            } => Ok(Some(SearchPage {
                items,
                has_more,
                total_matches,
            })),
            SearchResponse::Error(e) => Err(e),
            _ => Err("Unexpected response type".into()),
        }
    })();

    unsafe {
        let _ = CloseHandle(pipe);
    }

    result
}

/// Ask the service to warm its in-memory index, bringing paged-out memory back to RAM.
/// Fire-and-forget: the service responds immediately and warms in the background.
pub fn warm_index() -> Result<(), String> {
    let pipe = open_pipe()?;

    let result = (|| {
        write_message(pipe, &SearchRequest::WarmIndex)?;
        let response = read_validated_response(pipe, CONTROL_PIPE_IO_TIMEOUT_MS)?;

        match response {
            SearchResponse::WarmStarted => Ok(()),
            SearchResponse::Error(e) => Err(e),
            _ => Err("Unexpected response type".into()),
        }
    })();

    unsafe {
        let _ = CloseHandle(pipe);
    }

    result
}

/// Check if the service is running.
pub fn ping() -> bool {
    let pipe = match open_pipe() {
        Ok(pipe) => pipe,
        Err(e) => {
            // Service may be saturated but alive; don't mark as offline immediately.
            if e.contains("All pipe instances are busy") {
                log::debug!("[GLOBAL-SEARCH] Ping: service busy");
                return true;
            }
            return false;
        }
    };

    let ping_write = write_message(pipe, &SearchRequest::Ping);
    let ping_read = if ping_write.is_ok() {
        read_validated_response(pipe, CONTROL_PIPE_IO_TIMEOUT_MS)
    } else {
        Err(ping_write
            .err()
            .unwrap_or_else(|| "Ping write failed".to_string()))
    };

    unsafe {
        let _ = CloseHandle(pipe);
    }

    match &ping_read {
        Ok(SearchResponse::Pong) => true,
        Ok(_) => false,
        Err(e) => {
            // Transient pipe errors still mean the service is alive.
            if is_transient_pipe_error(e) {
                return true;
            }
            log::warn!("[GLOBAL-SEARCH] Ping failed: {}", e);
            false
        }
    }
}

fn is_transient_pipe_error(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("all pipe instances are busy")
        || m.contains("no process is on the other end of the pipe")
        || m.contains("pipe closed during read")
        || m.contains("peeknamedpipe failed")
        || m.contains("search service timeout")
        || m.contains("readfile failed")
        || m.contains("writefile failed")
}

/// Get index status from the service.
pub fn get_status() -> Result<IndexStatusInfo, String> {
    let pipe = open_pipe()?;

    let result = (|| {
        write_message(pipe, &SearchRequest::GetStatus)?;
        let response = read_validated_response(pipe, CONTROL_PIPE_IO_TIMEOUT_MS)?;

        match response {
            SearchResponse::Status(info) => Ok(info),
            SearchResponse::Error(e) => Err(e),
            _ => Err("Unexpected response type".into()),
        }
    })();

    unsafe {
        let _ = CloseHandle(pipe);
    }

    result
}

/// Timeout for the lightweight CheckPathsModified request.
const CHECK_PATHS_TIMEOUT_MS: u64 = 2_000;

/// Timeout for the FolderSize request. NTFS folder sizes come from the
/// service's indexed subtree totals, but startup can still race with size
/// loading on the service side.
const FOLDER_SIZE_TIMEOUT_MS: u64 = 8_000;

/// Timeout for the DiskAnalysis snapshot transfer. The service-side watchdog
/// kills idle connections at 30 s, so this only needs to outlive a healthy
/// large transfer.
const DISK_ANALYSIS_HEADER_TIMEOUT_MS: u64 = 90_000;
const DISK_ANALYSIS_PAYLOAD_TIMEOUT_MS: u64 = 45_000;
/// Default response payload cap for all other request types.
const DEFAULT_MAX_RESPONSE_PAYLOAD: usize = 1024 * 1024;

/// Ask the search service which of the given directory paths have been
/// modified (via USN journal) within the last `threshold_secs` seconds.
/// Returns the subset of paths that changed. Useful for tab-switch staleness
/// detection on NTFS volumes without any disk I/O in the app process.
pub fn check_paths_modified(paths: &[String], threshold_secs: u32) -> Result<Vec<String>, String> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }

    let pipe = open_pipe()?;

    let result = (|| {
        let request = SearchRequest::CheckPathsModified {
            paths: paths.to_vec(),
            threshold_secs,
        };
        write_message(pipe, &request)?;
        let response = read_validated_response(pipe, CHECK_PATHS_TIMEOUT_MS)?;

        match response {
            SearchResponse::PathsModified { modified } => Ok(modified),
            SearchResponse::Error(e) => Err(e),
            _ => Err("Unexpected response type".into()),
        }
    })();

    unsafe {
        let _ = CloseHandle(pipe);
    }

    result
}

/// Request the total size of a folder from the search service's in-memory
/// MFT-based index. Only works for NTFS volumes with sizes loaded.
/// Returns `(total_size, file_count, folder_count)` on success.
pub fn folder_size(path: &std::path::Path) -> Result<(u64, u64, u64), String> {
    let path_str = path.to_string_lossy().to_string();
    let pipe = open_pipe()?;

    let result = (|| {
        let request = SearchRequest::FolderSize { path: path_str };
        write_message(pipe, &request)?;
        let response = read_validated_response(pipe, FOLDER_SIZE_TIMEOUT_MS)?;

        match response {
            SearchResponse::FolderSize {
                total_size,
                file_count,
                folder_count,
                ..
            } => Ok((total_size, file_count, folder_count)),
            SearchResponse::Error(e) => Err(e),
            _ => Err("Unexpected response type".into()),
        }
    })();

    unsafe {
        let _ = CloseHandle(pipe);
    }

    result
}

/// Request a full-volume snapshot for disk usage analysis from the search
/// service's in-memory MFT/USN index. NTFS volumes only; the service copies
/// its live index (no new disk I/O).
pub fn fetch_disk_analysis(drive_letter: char) -> Result<DiskAnalysisSnapshot, String> {
    fetch_disk_analysis_cancellable(drive_letter, || false)?
        .ok_or_else(|| "Disk analysis cancelled".to_string())
}

/// Cancellable variant used by the standalone analyzer's latest-wins worker.
/// Returning `Ok(None)` means a newer request superseded this transfer.
pub fn fetch_disk_analysis_cancellable<F>(
    drive_letter: char,
    is_cancelled: F,
) -> Result<Option<DiskAnalysisSnapshot>, String>
where
    F: Fn() -> bool,
{
    let requested_letter = drive_letter.to_ascii_uppercase();
    let request = SearchRequest::DiskAnalysis {
        drive_letter: requested_letter,
    };
    request.validate()?;

    let pipe = open_pipe()?;
    let result = (|| {
        if is_cancelled() {
            return Ok(None);
        }
        write_message(pipe, &request)?;
        let Some(response): Option<SearchResponse> = read_response_cancellable(
            pipe,
            DISK_ANALYSIS_HEADER_TIMEOUT_MS,
            DISK_ANALYSIS_PAYLOAD_TIMEOUT_MS,
            mtt_search_protocol::MAX_DISK_ANALYSIS_PAYLOAD_BYTES,
            &is_cancelled,
        )?
        else {
            return Ok(None);
        };
        response.validate()?;

        match response {
            SearchResponse::DiskAnalysis(snapshot)
                if snapshot.drive_letter.to_ascii_uppercase() == requested_letter =>
            {
                Ok(Some(*snapshot))
            }
            SearchResponse::DiskAnalysis(snapshot) => Err(format!(
                "Disk analysis response letter mismatch: requested {}, received {}",
                requested_letter, snapshot.drive_letter
            )),
            SearchResponse::Error(e) => Err(e),
            _ => Err("Unexpected response type".into()),
        }
    })();

    unsafe {
        let _ = CloseHandle(pipe);
    }

    result
}

/// Request a point-in-time health snapshot for a physical drive.
pub fn drive_health(drive_letter: char, background: bool) -> Result<DriveHealthSnapshot, String> {
    let requested_letter = drive_letter.to_ascii_uppercase();
    let request = SearchRequest::GetDriveHealth {
        drive_letter: requested_letter,
        background,
    };
    request.validate()?;

    let pipe = open_pipe()?;
    let result = (|| {
        write_message(pipe, &request)?;
        let response = read_validated_response(pipe, DRIVE_HEALTH_PIPE_IO_TIMEOUT_MS)?;

        match response {
            SearchResponse::DriveHealth(snapshot)
                if snapshot.drive_letter.to_ascii_uppercase() == requested_letter =>
            {
                Ok(*snapshot)
            }
            SearchResponse::DriveHealth(snapshot) => Err(format!(
                "Drive health response letter mismatch: requested {}, received {}",
                requested_letter, snapshot.drive_letter
            )),
            SearchResponse::Error(error) => Err(error),
            _ => Err("Unexpected response type".into()),
        }
    })();

    unsafe {
        let _ = CloseHandle(pipe);
    }

    result
}

fn open_pipe() -> Result<HANDLE, String> {
    let pipe_name_wide: Vec<u16> = PIPE_NAME.encode_utf16().chain(std::iter::once(0)).collect();

    // Only retry on PIPE_BUSY (service alive but all instances occupied).
    // FILE_NOT_FOUND means the service isn't running — fail immediately
    // instead of blocking the worker thread for seconds.
    const BUSY_RETRY_COUNT: usize = 6;
    const BUSY_WAIT_MS: u64 = 150;

    let mut last_error = String::from("Search service not available");
    // SEC/UX: SECURITY_SQOS_PRESENT (0x00100000) | SECURITY_IMPERSONATION (0x00020000).
    // Without these flags the named-pipe client defaults to SECURITY_ANONYMOUS,
    // which means the (trusted, LocalSystem) service cannot impersonate the
    // client to perform NT access checks on resources the client owns. The
    // service-side authorization (`current_client_can_read_path`) needs at
    // least Impersonation level to call CreateFileW(GENERIC_READ, path) under
    // the client's token; otherwise every system folder the user CAN read
    // would still be reported as inaccessible. The service is trusted code
    // we wrote, so granting it impersonation rights is intentional.
    const FILE_FLAGS: u32 = FILE_ATTRIBUTE_NORMAL.0 | 0x00100000 | 0x00020000;
    for _ in 0..BUSY_RETRY_COUNT {
        unsafe {
            match CreateFileW(
                PCWSTR(pipe_name_wide.as_ptr()),
                PIPE_CLIENT_ACCESS, // Read access + write data, no create-instance right.
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(FILE_FLAGS),
                None,
            ) {
                Ok(handle) => {
                    // SEC: Verify the server process is the legitimate search service.
                    // A rogue process could squat the pipe name and impersonate the service.
                    if let Err(e) = verify_server_process(handle) {
                        log::warn!("[SEARCH-CLIENT] Pipe server verification failed: {}", e);
                        let _ = CloseHandle(handle);
                        return Err(format!("Pipe server verification failed: {}", e));
                    }
                    return Ok(handle);
                }
                Err(e) => {
                    let code = e.code();
                    if code == ERROR_PIPE_BUSY.to_hresult() {
                        // Service is alive but all pipe instances are busy — worth retrying.
                        last_error = "All pipe instances are busy".to_string();
                        std::thread::sleep(std::time::Duration::from_millis(BUSY_WAIT_MS));
                        continue;
                    }
                    // FILE_NOT_FOUND or any other error — service not running, fail fast.
                    return Err(format!("Search service not available: {}", e));
                }
            }
        }
    }

    Err(last_error)
}

/// SEC: Verify that the named pipe server belongs to the legitimate search service.
///
/// Threat model: a non-privileged local attacker pre-creates the pipe name
/// `\\.\pipe\MTTFileManagerSearch` to squat the service identity and trick
/// the app into talking to it. The check must work in BOTH supported
/// runtime scenarios:
///
///   1. **Service mode (production)**: service is registered with SCM and
///      runs as `NT AUTHORITY\SYSTEM` (S-1-5-18). App runs as a non-elevated
///      normal user.
///   2. **Console mode (debugging)**: service binary is launched directly
///      from an *elevated* (admin) terminal — it needs admin to read USN/MFT.
///      App still runs as a non-elevated normal user. So the server runs at
///      High integrity while the app is at Medium.
///
/// A bare `ERROR_ACCESS_DENIED` from `OpenProcess` is not enough to prove the
/// peer is legitimate: another elevated process could squat the pipe.  We first
/// ask SCM for the registered running service PID.  Only console-mode fallback
/// uses process/session/path checks, preserving the elevated developer workflow
/// without accepting arbitrary same-name pipe servers.
fn verify_server_process(pipe: HANDLE) -> Result<(), String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle as Win32CloseHandle, ERROR_ACCESS_DENIED};
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let mut server_pid: u32 = 0;
    unsafe {
        GetNamedPipeServerProcessId(pipe, &mut server_pid)
            .map_err(|e| format!("GetNamedPipeServerProcessId failed: {}", e))?;
    }
    if server_pid == 0 {
        return Err("Server PID is 0".into());
    }

    if let Some(service_pid) = query_running_search_service_pid()? {
        if service_pid == server_pid {
            log::debug!(
                "[SEARCH-CLIENT] Pipe server pid {} matches SCM service pid",
                server_pid
            );
            return Ok(());
        }
        return Err(format!(
            "Pipe server pid {} does not match running SCM service pid {}",
            server_pid, service_pid
        ));
    }

    // No registered running service was found. Treat this as console-mode
    // development and require same-session plus image checks where available.
    let process = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, server_pid) }
    {
        Ok(h) => h,
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
            let server_session = named_pipe_server_session_id(pipe)?;
            let current_session = current_process_session_id()?;
            if server_session == current_session {
                let basename = process_basename_from_snapshot(server_pid)?;
                if basename != "mtt-search-service.exe" {
                    return Err(format!(
                        "Inaccessible same-session pipe server image is '{}', expected 'mtt-search-service.exe'",
                        basename
                    ));
                }
                log::debug!(
                    "[SEARCH-CLIENT] OpenProcess denied for console-mode server pid {} in session {}, Toolhelp basename verified",
                    server_pid,
                    server_session
                );
                return Ok(());
            }
            log::debug!(
                "[SEARCH-CLIENT] OpenProcess denied for server pid {} in session {}, current session {}",
                server_pid,
                server_session,
                current_session
            );
            return Err(
                "Pipe server process is inaccessible and not in the current session".into(),
            );
        }
        Err(e) => {
            return Err(format!(
                "OpenProcess(server pid {}) failed: {}",
                server_pid, e
            ));
        }
    };
    struct ProcGuard(HANDLE);
    impl Drop for ProcGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = Win32CloseHandle(self.0);
            }
        }
    }
    let _proc_guard = ProcGuard(process);

    // (a) Full image path lookup.
    let mut path_buf = [0u16; 1024];
    let mut path_len = path_buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            PWSTR(path_buf.as_mut_ptr()),
            &mut path_len,
        )
        .map_err(|e| format!("QueryFullProcessImageNameW failed: {}", e))?;
    }
    let exe_path = String::from_utf16_lossy(&path_buf[..path_len as usize]);
    let basename = std::path::Path::new(&exe_path)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if basename != "mtt-search-service.exe" {
        return Err(format!(
            "Server image basename is '{}', expected 'mtt-search-service.exe'",
            basename
        ));
    }

    ensure_service_image_is_sibling(&exe_path)?;

    // (b) Token user SID must be either LocalSystem (S-1-5-18) OR the same
    // user that the current app process is running under. The latter covers
    // the elevated console-mode case where both processes run as the same
    // interactive user (but at different integrity levels).
    let server_sid =
        read_token_user_sid(process).map_err(|e| format!("read server token: {}", e))?;
    const LOCAL_SYSTEM_SID: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
    if server_sid == LOCAL_SYSTEM_SID {
        return Ok(());
    }
    let our_sid =
        read_token_user_sid(unsafe { windows::Win32::System::Threading::GetCurrentProcess() })
            .map_err(|e| format!("read current token: {}", e))?;
    if server_sid == our_sid {
        return Ok(());
    }

    Err("Server token SID is neither LocalSystem nor the current user".into())
}

fn process_basename_from_snapshot(pid: u32) -> Result<String, String> {
    use windows::Win32::Foundation::CloseHandle as Win32CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|e| format!("CreateToolhelp32Snapshot failed: {}", e))?;

    struct SnapshotGuard(HANDLE);
    impl Drop for SnapshotGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = Win32CloseHandle(self.0);
            }
        }
    }
    let _guard = SnapshotGuard(snapshot);

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };

    unsafe {
        Process32FirstW(snapshot, &mut entry)
            .map_err(|e| format!("Process32FirstW failed: {}", e))?;
    }

    loop {
        if entry.th32ProcessID == pid {
            let end = entry
                .szExeFile
                .iter()
                .position(|&ch| ch == 0)
                .unwrap_or(entry.szExeFile.len());
            return Ok(String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase());
        }

        if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
            break;
        }
    }

    Err(format!(
        "process pid {} was not present in Toolhelp snapshot",
        pid
    ))
}

fn query_running_search_service_pid() -> Result<Option<u32>, String> {
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_HANDLE,
        SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
        SERVICE_STATUS_PROCESS,
    };

    struct ServiceHandleGuard(SC_HANDLE);
    impl Drop for ServiceHandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseServiceHandle(self.0);
            }
        }
    }

    let manager =
        match unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) } {
            Ok(handle) => handle,
            Err(e) => {
                log::debug!("[SEARCH-CLIENT] OpenSCManagerW failed: {}", e);
                return Ok(None);
            }
        };
    let _manager_guard = ServiceHandleGuard(manager);

    let service_name = wide_null("MTTFileManagerSearch");
    let service =
        match unsafe { OpenServiceW(manager, PCWSTR(service_name.as_ptr()), SERVICE_QUERY_STATUS) }
        {
            Ok(handle) => handle,
            Err(e) => {
                log::debug!("[SEARCH-CLIENT] OpenServiceW failed: {}", e);
                return Ok(None);
            }
        };
    let _service_guard = ServiceHandleGuard(service);

    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut bytes_needed = 0u32;
    let status_bytes = unsafe {
        std::slice::from_raw_parts_mut(
            (&mut status as *mut SERVICE_STATUS_PROCESS).cast::<u8>(),
            std::mem::size_of::<SERVICE_STATUS_PROCESS>(),
        )
    };
    unsafe {
        QueryServiceStatusEx(
            service,
            SC_STATUS_PROCESS_INFO,
            Some(status_bytes),
            &mut bytes_needed,
        )
        .map_err(|e| format!("QueryServiceStatusEx failed: {}", e))?;
    }

    if status.dwCurrentState == SERVICE_RUNNING && status.dwProcessId != 0 {
        Ok(Some(status.dwProcessId))
    } else {
        Ok(None)
    }
}

fn named_pipe_server_session_id(pipe: HANDLE) -> Result<u32, String> {
    let mut session_id = 0u32;
    unsafe {
        GetNamedPipeServerSessionId(pipe, &mut session_id)
            .map_err(|e| format!("GetNamedPipeServerSessionId failed: {}", e))?;
    }
    Ok(session_id)
}

fn current_process_session_id() -> Result<u32, String> {
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::GetCurrentProcessId;

    let mut session_id = 0u32;
    unsafe {
        ProcessIdToSessionId(GetCurrentProcessId(), &mut session_id)
            .map_err(|e| format!("ProcessIdToSessionId failed: {}", e))?;
    }
    Ok(session_id)
}

fn ensure_service_image_is_sibling(service_image_path: &str) -> Result<(), String> {
    let current_exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {}", e))?;
    let current_dir = current_exe
        .parent()
        .ok_or_else(|| "Current executable has no parent directory".to_string())?;
    let service_dir = std::path::Path::new(service_image_path)
        .parent()
        .ok_or_else(|| "Server executable has no parent directory".to_string())?;

    if paths_equivalent_case_insensitive(current_dir, service_dir) {
        return Ok(());
    }

    Err(format!(
        "Server executable is not in the app directory: {}",
        service_image_path
    ))
}

fn paths_equivalent_case_insensitive(left: &std::path::Path, right: &std::path::Path) -> bool {
    let left_norm = std::fs::canonicalize(left).unwrap_or_else(|_| left.to_path_buf());
    let right_norm = std::fs::canonicalize(right).unwrap_or_else(|_| right.to_path_buf());
    left_norm
        .to_string_lossy()
        .eq_ignore_ascii_case(&right_norm.to_string_lossy())
}

fn wide_null(value: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;

    std::ffi::OsStr::new(value)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Read the `TokenUser` SID octet sequence from a process handle's token.
fn read_token_user_sid(process: HANDLE) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::CloseHandle as Win32CloseHandle;
    use windows::Win32::Security::{
        GetLengthSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Threading::OpenProcessToken;

    let mut token: HANDLE = HANDLE::default();
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token)
            .map_err(|e| format!("OpenProcessToken failed: {}", e))?;
    }
    struct TokenGuard(HANDLE);
    impl Drop for TokenGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = Win32CloseHandle(self.0);
            }
        }
    }
    let _tg = TokenGuard(token);

    let mut needed: u32 = 0;
    unsafe {
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
    }
    if needed == 0 || needed as usize > 4096 {
        return Err(format!("unexpected TokenUser size: {}", needed));
    }
    let mut buffer = vec![0u8; needed as usize];
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut _),
            needed,
            &mut needed,
        )
        .map_err(|e| format!("GetTokenInformation failed: {}", e))?;
    }
    let token_user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
    let sid_ptr = token_user.User.Sid;
    if sid_ptr.is_invalid() {
        return Err("Token SID is null".into());
    }
    let len = unsafe { GetLengthSid(sid_ptr) } as usize;
    if len == 0 || len > 256 {
        return Err(format!("Unexpected SID length: {}", len));
    }
    let mut sid_bytes = vec![0u8; len];
    unsafe {
        std::ptr::copy_nonoverlapping(sid_ptr.0 as *const u8, sid_bytes.as_mut_ptr(), len);
    }
    Ok(sid_bytes)
}

fn write_message<T: serde::Serialize>(pipe: HANDLE, msg: &T) -> Result<(), String> {
    let encoded = encode_message(msg)?;
    write_all(pipe, &encoded)
}

fn write_all(pipe: HANDLE, data: &[u8]) -> Result<(), String> {
    let mut offset = 0usize;

    while offset < data.len() {
        let mut bytes_written: u32 = 0;
        unsafe {
            WriteFile(pipe, Some(&data[offset..]), Some(&mut bytes_written), None)
                .map_err(|e| format!("WriteFile failed: {}", e))?;
        }

        if bytes_written == 0 {
            return Err("Pipe closed during write".into());
        }

        let written = bytes_written as usize;
        if written > data.len().saturating_sub(offset) {
            return Err("WriteFile wrote beyond buffer bounds".into());
        }

        offset += written;
    }

    Ok(())
}

fn read_response<T: for<'de> serde::Deserialize<'de>>(
    pipe: HANDLE,
    timeout_ms: u64,
    max_payload_bytes: usize,
) -> Result<T, String> {
    // Read 4-byte length prefix
    let mut len_buf = [0u8; 4];
    read_exact_with_timeout(pipe, &mut len_buf, timeout_ms)?;

    let payload_len = u32::from_le_bytes(len_buf) as usize;
    if payload_len == 0 || payload_len > max_payload_bytes {
        return Err(format!(
            "Invalid payload length: {} (max {})",
            payload_len, max_payload_bytes
        ));
    }

    // Read payload
    let mut payload = vec![0u8; payload_len];
    read_exact_with_timeout(pipe, &mut payload, timeout_ms)?;

    decode_message(&payload)
}

fn read_response_cancellable<T, F>(
    pipe: HANDLE,
    header_timeout_ms: u64,
    payload_timeout_ms: u64,
    max_payload_bytes: usize,
    is_cancelled: &F,
) -> Result<Option<T>, String>
where
    T: for<'de> serde::Deserialize<'de>,
    F: Fn() -> bool,
{
    let mut len_buf = [0u8; 4];
    if !read_exact_cancellable(pipe, &mut len_buf, header_timeout_ms, is_cancelled)? {
        return Ok(None);
    }
    let payload_len = u32::from_le_bytes(len_buf) as usize;
    if payload_len == 0 || payload_len > max_payload_bytes {
        return Err(format!(
            "Invalid payload length: {} (max {})",
            payload_len, max_payload_bytes
        ));
    }
    if is_cancelled() {
        return Ok(None);
    }
    let mut payload = vec![0u8; payload_len];
    if !read_exact_cancellable(pipe, &mut payload, payload_timeout_ms, is_cancelled)? {
        return Ok(None);
    }
    decode_message(&payload).map(Some)
}

/// Reads and validates a [`SearchResponse`] from the pipe. Returns an error if
/// the response fails post-deserialization validation (e.g. too many items).
fn read_validated_response(pipe: HANDLE, timeout_ms: u64) -> Result<SearchResponse, String> {
    let resp: SearchResponse = read_response(pipe, timeout_ms, DEFAULT_MAX_RESPONSE_PAYLOAD)?;
    resp.validate()?;
    Ok(resp)
}

fn read_exact_with_timeout(pipe: HANDLE, buf: &mut [u8], timeout_ms: u64) -> Result<(), String> {
    let start = std::time::Instant::now();
    let mut offset = 0usize;

    while offset < buf.len() {
        if start.elapsed() > std::time::Duration::from_millis(timeout_ms) {
            return Err(format!(
                "Search service timeout waiting response ({}ms)",
                timeout_ms
            ));
        }

        let mut total_avail: u32 = 0;
        unsafe {
            PeekNamedPipe(pipe, None, 0, None, Some(&mut total_avail), None)
                .map_err(|e| format!("PeekNamedPipe failed: {}", e))?;
        }

        if total_avail == 0 {
            std::thread::sleep(std::time::Duration::from_millis(PIPE_POLL_INTERVAL_MS));
            continue;
        }

        let remaining = buf.len() - offset;
        let to_read = remaining.min(total_avail as usize);
        let mut bytes_read: u32 = 0;
        unsafe {
            ReadFile(
                pipe,
                Some(&mut buf[offset..offset + to_read]),
                Some(&mut bytes_read),
                None,
            )
            .map_err(|e| format!("ReadFile failed: {}", e))?;
        }

        if bytes_read == 0 {
            return Err("Pipe closed during read".into());
        }

        offset += bytes_read as usize;
    }

    Ok(())
}

fn read_exact_cancellable<F>(
    pipe: HANDLE,
    buf: &mut [u8],
    timeout_ms: u64,
    is_cancelled: &F,
) -> Result<bool, String>
where
    F: Fn() -> bool,
{
    let start = std::time::Instant::now();
    let mut offset = 0usize;
    while offset < buf.len() {
        if is_cancelled() {
            return Ok(false);
        }
        if start.elapsed() > std::time::Duration::from_millis(timeout_ms) {
            return Err(format!(
                "Search service timeout waiting response ({}ms)",
                timeout_ms
            ));
        }
        let mut total_avail = 0u32;
        unsafe {
            PeekNamedPipe(pipe, None, 0, None, Some(&mut total_avail), None)
                .map_err(|e| format!("PeekNamedPipe failed: {}", e))?;
        }
        if total_avail == 0 {
            std::thread::sleep(std::time::Duration::from_millis(PIPE_POLL_INTERVAL_MS));
            continue;
        }
        let to_read = (buf.len() - offset).min(total_avail as usize);
        let mut bytes_read = 0u32;
        unsafe {
            ReadFile(
                pipe,
                Some(&mut buf[offset..offset + to_read]),
                Some(&mut bytes_read),
                None,
            )
            .map_err(|e| format!("ReadFile failed: {}", e))?;
        }
        if bytes_read == 0 {
            return Err("Pipe closed during read".into());
        }
        offset += bytes_read as usize;
    }
    Ok(true)
}
