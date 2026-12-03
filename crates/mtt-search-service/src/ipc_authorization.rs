use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::RevertToSelf;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Pipes::ImpersonateNamedPipeClient;
use windows::Win32::System::Pipes::PeekNamedPipe;

use crate::file_index;
use crate::volume_indices::VolumeIndexHandle;
use mtt_search_protocol::{SearchCursor, SearchResultItem};

mod client_identity;
mod dir_auth_cache;
mod match_count;
mod page_collector;
pub(crate) use client_identity::{
    inspect_file_manager_client, trusted_file_manager_client, ClientIdentityError,
};
use dir_auth_cache::DirAuthorizer;
pub use match_count::collect_authorized_match_count;
use page_collector::AuthorizedPageCollector;

#[cfg(test)]
pub(crate) use client_identity::os_fixture::with_restricting_sid;

const AUTHZ_RAW_BATCH_SIZE: usize = 512;
const AUTHZ_MAX_RAW_CANDIDATES: usize = 32_768;
const CLIENT_CONNECTION_CHECK_INTERVAL: usize = 16;
const GENERIC_READ: u32 = 0x80000000;

/// Maximum wall-clock time for the entire authorization loop.  Must be
/// shorter than the client-side pipe I/O timeout (8 s) so the service
/// always sends a response before the client gives up.  When the deadline
/// is reached, the service returns whatever authorized results it has
/// collected so far with a cursor to continue from.
const AUTHZ_RESPONSE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(6);

pub struct AuthorizedSearchPage {
    pub items: Vec<SearchResultItem>,
    pub next_cursor: Option<SearchCursor>,
    pub timings: Option<SearchPageTimings>,
}

pub struct SearchPageTimings {
    pub candidates: u64,
    pub index_us: u64,
    pub authorization_us: u64,
}

pub(crate) struct PipeImpersonationGuard {
    active: bool,
}

impl PipeImpersonationGuard {
    pub(crate) fn new(pipe: HANDLE) -> Result<Self, String> {
        match unsafe { ImpersonateNamedPipeClient(pipe) } {
            Ok(()) => Ok(Self { active: true }),
            Err(e) => Err(format!("ImpersonateNamedPipeClient failed: {}", e)),
        }
    }
}

impl Drop for PipeImpersonationGuard {
    fn drop(&mut self) {
        if self.active {
            if let Err(err) = unsafe { RevertToSelf() } {
                eprintln!(
                    "[IPC] RevertToSelf failed after pipe impersonation: {}",
                    err
                );
            }
            self.active = false;
        }
    }
}

pub(crate) fn current_client_can_read_path(full_path: &str) -> bool {
    let wide_path: Vec<u16> = OsStr::new(full_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let flags = FILE_FLAGS_AND_ATTRIBUTES(FILE_ATTRIBUTE_NORMAL.0 | FILE_FLAG_BACKUP_SEMANTICS.0);

    unsafe {
        match CreateFileW(
            PCWSTR(wide_path.as_ptr()),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            flags,
            None,
        ) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                true
            }
            Err(e) => {
                eprintln!(
                    "[IPC-AUTHZ] CreateFileW(GENERIC_READ) denied for {}: {}",
                    crate::redact_paths(full_path),
                    e
                );
                false
            }
        }
    }
}

/// Check if the impersonated client can read a parent directory.
/// Uses the same `CreateFileW` approach but with `FILE_FLAG_BACKUP_SEMANTICS`
/// which is required for opening directories.
#[inline]
fn parent_dir_of(full_path: &str) -> Option<&str> {
    // Fast rsearch for the last backslash (Windows paths).
    // Avoid allocating a PathBuf — just work with the raw string.
    let idx = full_path.rfind('\\')?;
    if idx == 0 {
        return None;
    }
    // Keep drive root like "C:\" intact (don't strip to "C:")
    if idx == 2 && full_path.as_bytes().get(1) == Some(&b':') {
        return Some(&full_path[..3]);
    }
    Some(&full_path[..idx])
}

#[inline]
fn ensure_client_connected(pipe: HANDLE) -> Result<(), String> {
    let mut total_avail = 0u32;
    unsafe {
        PeekNamedPipe(pipe, None, 0, None, Some(&mut total_avail), None)
            .map_err(|_| "Client disconnected".to_string())?;
    }
    Ok(())
}

pub fn collect_authorized_search_page<'a>(
    pipe: HANDLE,
    handles: &[VolumeIndexHandle],
    query: impl Into<mtt_search_protocol::search_pattern::SearchPattern<'a>>,
    filter: &file_index::RecordFilter,
    cursor: Option<SearchCursor>,
    limit: usize,
) -> Result<AuthorizedSearchPage, String> {
    let query = query.into();
    if limit == 0 || query.is_empty() {
        return Ok(AuthorizedSearchPage {
            items: Vec::new(),
            next_cursor: None,
            timings: None,
        });
    }

    let mut dirs = DirAuthorizer::for_pipe(pipe, handles);
    // All filesystem access checks below execute in the caller's security context.
    let _impersonation = PipeImpersonationGuard::new(pipe)?;
    let response_deadline = std::time::Instant::now() + AUTHZ_RESPONSE_DEADLINE;

    let first_batch_size = limit.saturating_add(1).min(AUTHZ_RAW_BATCH_SIZE);
    let index_started = crate::startup_trace::is_enabled().then(std::time::Instant::now);
    let mut authorization_time = std::time::Duration::ZERO;
    let mut candidates = 0;
    let mut collector = AuthorizedPageCollector::new(limit);

    let end = file_index::visit_search_batches(
        handles,
        query,
        filter,
        cursor,
        file_index::BatchLimits {
            first: first_batch_size,
            candidates: AUTHZ_MAX_RAW_CANDIDATES,
        },
        || ensure_client_connected(pipe),
        |drive, batch| {
            let started = index_started.map(|_| std::time::Instant::now());
            candidates += batch.len() as u64;
            let progress = collector.visit(
                drive,
                batch,
                |parent, security| dirs.is_allowed(parent, security, current_client_can_read_path),
                current_client_can_read_path,
                |_| {
                    ensure_client_connected(pipe)?;
                    Ok(std::time::Instant::now() < response_deadline)
                },
            );
            if let Some(started) = started {
                authorization_time += started.elapsed();
            }
            progress
        },
    )?;
    let mut page = collector.finish(end, cursor)?;
    if let Some(index_started) = index_started {
        page.timings = Some(SearchPageTimings {
            candidates,
            index_us: index_started
                .elapsed()
                .saturating_sub(authorization_time)
                .as_micros() as u64,
            authorization_us: authorization_time.as_micros() as u64,
        });
    }
    Ok(page)
}

#[cfg(test)]
mod regression_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use mtt_search_protocol::SearchFilter;

    #[test]
    fn returns_empty_for_zero_limit_or_empty_query() {
        let empty_indices = Vec::new();
        let res_zero = collect_authorized_search_page(
            HANDLE(std::ptr::null_mut()),
            &empty_indices,
            "abc",
            &file_index::RecordFilter::new(&SearchFilter::default()),
            None,
            0,
        )
        .expect("zero-limit should succeed");
        assert!(res_zero.items.is_empty());
        assert!(res_zero.next_cursor.is_none());

        let res_empty_query = collect_authorized_search_page(
            HANDLE(std::ptr::null_mut()),
            &empty_indices,
            "",
            &file_index::RecordFilter::new(&SearchFilter::default()),
            None,
            10,
        )
        .expect("empty-query should succeed");
        assert!(res_empty_query.items.is_empty());
        assert!(res_empty_query.next_cursor.is_none());
    }
}
