use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::RevertToSelf;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetFileAttributesW, FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    INVALID_FILE_ATTRIBUTES, OPEN_EXISTING,
};
use windows::Win32::System::Pipes::ImpersonateNamedPipeClient;
use windows::Win32::System::Pipes::PeekNamedPipe;

use crate::file_index;
use crate::volume_indices::VolumeIndexHandle;
use mtt_search_protocol::SearchResultItem;

mod client_identity;
pub(crate) use client_identity::{
    inspect_file_manager_client, trusted_file_manager_client, ClientIdentityError,
};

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
/// collected so far with `has_more: true`.
const AUTHZ_RESPONSE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(6);

pub struct AuthorizedSearchPage {
    pub items: Vec<SearchResultItem>,
    pub has_more: bool,
    pub total_matches: Option<u32>,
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

#[inline]
fn exact_path_exists(full_path: &str) -> bool {
    let wide_path: Vec<u16> = OsStr::new(full_path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe { GetFileAttributesW(PCWSTR(wide_path.as_ptr())) != INVALID_FILE_ATTRIBUTES }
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

/// Look up (or populate) the per-directory authorization cache.
/// Returns `true` if the impersonated client can read files in the given
/// directory, caching the result so subsequent files in the same directory
/// are answered without a syscall.
#[inline]
fn is_parent_authorized(cache: &mut HashMap<String, bool>, parent: &str) -> bool {
    if let Some(&cached) = cache.get(parent) {
        return cached;
    }
    let ok = current_client_can_read_path(parent);
    cache.insert(parent.to_owned(), ok);
    ok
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

struct AuthorizedPageCollector {
    offset: usize,
    limit: usize,
    items: Vec<SearchResultItem>,
    total_seen: usize,
    candidates_checked: usize,
    found_next: bool,
}

impl AuthorizedPageCollector {
    fn new(offset: usize, limit: usize) -> Self {
        Self {
            offset,
            limit,
            items: Vec::with_capacity(limit.min(1024)),
            total_seen: 0,
            candidates_checked: 0,
            found_next: false,
        }
    }

    fn visit(
        &mut self,
        batch: impl IntoIterator<Item = file_index::SearchResult>,
        mut path_exists: impl FnMut(&str) -> bool,
        mut parent_authorized: impl FnMut(&str) -> bool,
        mut path_authorized: impl FnMut(&str) -> bool,
        mut should_continue: impl FnMut(usize) -> Result<bool, String>,
    ) -> Result<bool, String> {
        for result in batch {
            let candidate = self.candidates_checked;
            if candidate.is_multiple_of(CLIENT_CONNECTION_CHECK_INTERVAL)
                && !should_continue(candidate)?
            {
                return Ok(false);
            }
            self.candidates_checked += 1;
            if !path_exists(&result.full_path) {
                continue;
            }
            let authorized = match parent_dir_of(&result.full_path) {
                Some(parent) => parent_authorized(parent),
                None => path_authorized(&result.full_path),
            };
            if !authorized {
                continue;
            }
            self.total_seen += 1;
            if self.total_seen <= self.offset {
                continue;
            }
            if self.items.len() == self.limit {
                self.found_next = true;
                return Ok(false);
            }
            self.items.push(SearchResultItem {
                name: result.name,
                full_path: result.full_path,
                is_dir: result.is_dir,
                size: result.size,
            });
        }
        Ok(true)
    }

    fn finish(self, exhausted: bool) -> AuthorizedSearchPage {
        // A capped or interrupted empty page cannot advance the offset.
        let has_more = self.found_next || (!exhausted && !self.items.is_empty());
        AuthorizedSearchPage {
            items: self.items,
            has_more,
            total_matches: exhausted.then_some(self.total_seen.min(u32::MAX as usize) as u32),
            timings: None,
        }
    }
}

pub fn collect_authorized_search_page(
    pipe: HANDLE,
    handles: &[VolumeIndexHandle],
    query: &str,
    offset: usize,
    limit: usize,
) -> Result<AuthorizedSearchPage, String> {
    if limit == 0 || query.is_empty() {
        return Ok(AuthorizedSearchPage {
            items: Vec::new(),
            has_more: false,
            total_matches: Some(0),
            timings: None,
        });
    }

    // All filesystem access checks below execute in the caller's security context.
    let _impersonation = PipeImpersonationGuard::new(pipe)?;

    // Cache authorization results by parent directory to avoid redundant
    // CreateFileW calls for files in the same folder (common in search results).
    let mut dir_auth_cache: HashMap<String, bool> = HashMap::with_capacity(64);
    let response_deadline = std::time::Instant::now() + AUTHZ_RESPONSE_DEADLINE;

    let first_batch_size = offset
        .saturating_add(limit)
        .saturating_add(1)
        .min(AUTHZ_RAW_BATCH_SIZE);
    let index_started = crate::startup_trace::is_enabled().then(std::time::Instant::now);
    let mut authorization_time = std::time::Duration::ZERO;
    let mut candidates = 0;
    let mut collector = AuthorizedPageCollector::new(offset, limit);

    let exhausted = file_index::visit_search_batches(
        handles,
        query,
        first_batch_size,
        AUTHZ_MAX_RAW_CANDIDATES,
        || ensure_client_connected(pipe),
        |batch| {
            let started = index_started.map(|_| std::time::Instant::now());
            candidates += batch.len() as u64;
            let progress = collector.visit(
                batch,
                exact_path_exists,
                |parent| is_parent_authorized(&mut dir_auth_cache, parent),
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
    let mut page = collector.finish(exhausted);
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
struct AuthorizedPageRequest {
    raw_has_more: bool,
    offset: usize,
    limit: usize,
}

#[cfg(test)]
fn collect_existing_authorized_page(
    items: impl IntoIterator<Item = file_index::SearchResult>,
    request: AuthorizedPageRequest,
    path_exists: impl FnMut(&str) -> bool,
    parent_authorized: impl FnMut(&str) -> bool,
    path_authorized: impl FnMut(&str) -> bool,
    should_continue: impl FnMut(usize) -> Result<bool, String>,
) -> Result<AuthorizedSearchPage, String> {
    let mut collector = AuthorizedPageCollector::new(request.offset, request.limit);
    let all_visited = collector.visit(
        items,
        path_exists,
        parent_authorized,
        path_authorized,
        should_continue,
    )?;
    Ok(collector.finish(all_visited && !request.raw_has_more))
}

#[cfg(test)]
mod regression_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_index::{IndexState, SearchPage, SearchResult};

    #[test]
    fn returns_empty_for_zero_limit_or_empty_query() {
        let empty_indices = Vec::new();
        let res_zero = collect_authorized_search_page(
            HANDLE(std::ptr::null_mut()),
            &empty_indices,
            "abc",
            0,
            0,
        )
        .expect("zero-limit should succeed");
        assert!(res_zero.items.is_empty());
        assert!(!res_zero.has_more);
        assert_eq!(res_zero.total_matches, Some(0));

        let res_empty_query =
            collect_authorized_search_page(HANDLE(std::ptr::null_mut()), &empty_indices, "", 0, 10)
                .expect("empty-query should succeed");
        assert!(res_empty_query.items.is_empty());
        assert!(!res_empty_query.has_more);
        assert_eq!(res_empty_query.total_matches, Some(0));
    }

    #[test]
    fn filters_missing_exact_paths_before_parent_authorization() {
        let raw_items = vec![
            SearchResult {
                name: "file.txt".to_string(),
                full_path: r"C:\A\file.txt".to_string(),
                is_dir: false,
                size: 0,
            },
            SearchResult {
                name: "file.txt".to_string(),
                full_path: r"C:\B\file.txt".to_string(),
                is_dir: false,
                size: 0,
            },
        ];

        let mut checked_parents = Vec::new();
        let page = collect_existing_authorized_page(
            raw_items,
            AuthorizedPageRequest {
                raw_has_more: false,
                offset: 0,
                limit: 10,
            },
            |path| path != r"C:\A\file.txt",
            |parent| {
                checked_parents.push(parent.to_string());
                true
            },
            |_| true,
            |_| Ok(true),
        )
        .expect("filtering should succeed");

        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].full_path, r"C:\B\file.txt");
        assert_eq!(page.total_matches, Some(1));
        assert_eq!(checked_parents, vec![r"C:\B".to_string()]);
    }

    #[test]
    fn applies_offset_after_filtering_missing_exact_paths() {
        let raw_items = vec![
            SearchResult {
                name: "file.txt".to_string(),
                full_path: r"C:\A\file.txt".to_string(),
                is_dir: false,
                size: 0,
            },
            SearchResult {
                name: "file.txt".to_string(),
                full_path: r"C:\B\file.txt".to_string(),
                is_dir: false,
                size: 0,
            },
            SearchResult {
                name: "file.txt".to_string(),
                full_path: r"C:\C\file.txt".to_string(),
                is_dir: false,
                size: 0,
            },
        ];

        let page = collect_existing_authorized_page(
            raw_items,
            AuthorizedPageRequest {
                raw_has_more: false,
                offset: 1,
                limit: 10,
            },
            |path| path != r"C:\A\file.txt",
            |_| true,
            |_| true,
            |_| Ok(true),
        )
        .expect("filtering should succeed");

        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].full_path, r"C:\C\file.txt");
        assert_eq!(page.total_matches, Some(2));
    }

    #[test]
    fn search_result_contract_still_matches_expected_shape() {
        let sample = SearchResult {
            name: "a.txt".to_string(),
            full_path: r"C:\temp\a.txt".to_string(),
            is_dir: false,
            size: 0,
        };
        assert!(!sample.is_dir);
        assert!(sample.full_path.ends_with("a.txt"));

        let page = SearchPage {
            items: vec![sample],
            has_more: false,
            total_matches: Some(1),
        };
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.total_matches, Some(1));

        let state = IndexState::Ready;
        assert!(matches!(state, IndexState::Ready));
    }
}
