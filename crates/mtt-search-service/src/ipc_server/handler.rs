use std::collections::{BTreeMap, HashMap, HashSet};
use std::hint::black_box;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use windows::Win32::Foundation::HANDLE;

use crate::access_scope::{self, ClientScope, ClientToken};
use crate::file_index::IndexState;
use crate::indexing_progress::IndexingProgress;
use crate::ipc_authorization::{
    current_client_can_read_path, inspect_file_manager_client, ClientIdentityError,
    PipeImpersonationGuard,
};
use crate::security_policy::IpcSecurityPolicy;
use crate::volume_indices::{self, SharedVolumeIndices, VolumeIndexHandle};
use crate::volume_lifecycle::VolumeLifecycle;
use mtt_search_protocol::*;

use super::client_access::{require_index_client, require_trusted_metadata_client};
use super::folder_size_scope::FolderSizeScope;
use super::folder_size_snapshot::summary as indexed_folder_summary;
use super::live_directory::{self, LiveCheckError, LiveLookup};
use super::pipe_io::{read_message, send_response};

/// Minimum seconds between WarmIndex operations to prevent DoS via repeated warm requests.
const WARM_COOLDOWN_SECS: u64 = 60;
const ZERO_SIZE_FOLDER_REPAIR_LIMIT: usize = 4_096;

type FolderSizeSummary = (u64, u64, u64, u64);
type RepairedDirectorySummary = (u64, FolderSizeSummary);

/// Sizes still loading are worth waiting for; a failed load is not: it is
/// retried on a schedule of minutes, so clients back off instead of
/// retrying every request until their query deadline.
fn sizes_not_loaded_error(vol: &crate::file_index::VolumeIndex) -> &'static str {
    if vol.size_load_failed {
        "Sizes unavailable"
    } else {
        "Sizes not loaded"
    }
}

fn folder_size_needs_repair(
    total_size: u64,
    file_count: u64,
    zero_size_count: u64,
    has_pending_refreshes: bool,
) -> bool {
    file_count > 0 && (total_size == 0 || (has_pending_refreshes && zero_size_count > 0))
}

fn repair_missing_live_directory_record(
    handle: &VolumeIndexHandle,
    path: &str,
    frn: u64,
    is_reparse: bool,
    excluded: Option<&HashSet<u64>>,
) -> Result<RepairedDirectorySummary, &'static str> {
    let path = Path::new(path);
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .ok_or("Path has no directory name")?;
    let parent_path = path
        .parent()
        .and_then(|parent| parent.to_str())
        .ok_or("Path parent is not valid UTF-8")?;

    let mut vol = handle.write();
    if !matches!(vol.state, IndexState::Ready) {
        return Err("Volume not ready");
    }
    if !vol.sizes_loaded {
        return Err(sizes_not_loaded_error(&vol));
    }

    if let Some(record) = vol.records.get(&frn) {
        if !record.is_dir() {
            return Err("Path resolved to non-directory record");
        }
        return indexed_folder_summary(&vol, frn, excluded).map(|summary| (frn, summary));
    }

    let parent_frn = vol
        .resolve_path_to_frn(parent_path)
        .ok_or("Path parent not found in index")?;
    if !vol.insert_record(frn, name, parent_frn, true, is_reparse) {
        return Err("Name arena full");
    }

    indexed_folder_summary(&vol, frn, excluded).map(|summary| (frn, summary))
}

fn repair_suspicious_zero_folder_size(
    handle: &VolumeIndexHandle,
    drive_letter: char,
    path: &str,
    dir_frn: u64,
    summary: (u64, u64, u64, u64),
    has_pending_refreshes: bool,
    excluded: Option<&HashSet<u64>>,
) -> (u64, u64, u64) {
    let (total_size, file_count, folder_count, zero_size_count) = summary;

    // Repair only when the indexed summary is demonstrably suspicious:
    //   (a) total=0 with files present: all sizes are missing from the index.
    //   (b) has_pending_refreshes=true and one or more files have zero size:
    //       post-restart race condition where USN catch-up inserted new file FRNs
    //       (size=0) before the background pending_size_refresh task ran, causing
    //       folder totals to be severely underreported (e.g. 185 KB vs 1.30 GB).
    let needs_repair = folder_size_needs_repair(
        total_size,
        file_count,
        zero_size_count,
        has_pending_refreshes,
    );

    if !needs_repair {
        return (total_size, file_count, folder_count);
    }

    let volume = match crate::usn_journal::open_volume(drive_letter) {
        Ok(handle) => handle,
        Err(error) => {
            eprintln!(
                "[FOLDER-SIZE] live size refresh open-volume failed path={} reason={}",
                crate::redact_paths(path),
                crate::redact_paths(&error),
            );
            return (total_size, file_count, folder_count);
        }
    };

    let record_size = match crate::mft_reader::query_mft_geometry_pub(volume) {
        Ok(record_size) => record_size,
        Err(error) => {
            crate::usn_journal::close_volume(volume);
            eprintln!(
                "[FOLDER-SIZE] live size refresh geometry failed path={} reason={}",
                crate::redact_paths(path),
                crate::redact_paths(&error),
            );
            return (total_size, file_count, folder_count);
        }
    };

    let candidates: Vec<(u64, Option<String>)> = {
        let vol = handle.read();
        let candidates =
            vol.collect_zero_size_file_frns_in_subtree(dir_frn, ZERO_SIZE_FOLDER_REPAIR_LIMIT);

        let mut dir_cache = HashMap::new();
        candidates
            .into_iter()
            .map(|frn| {
                let path = crate::path_resolver::resolve_path_cached(frn, &vol, &mut dir_cache);
                (frn, path)
            })
            .collect()
    };

    let candidate_count = candidates.len();
    let (changed_count, refreshed_summary) = if candidates.is_empty() {
        (0usize, (total_size, file_count, folder_count))
    } else {
        let mut size_updates: Vec<(u64, u64)> = Vec::with_capacity(candidates.len());
        for (frn, resolved_path) in &candidates {
            let size =
                crate::mft_reader::read_single_file_size(volume, *frn, record_size).or_else(|| {
                    resolved_path.as_ref().and_then(|path| {
                        let path = if path.starts_with("\\\\?\\") {
                            path.clone()
                        } else {
                            format!(r"\\?\{}", path)
                        };
                        std::fs::metadata(path)
                            .ok()
                            .filter(|metadata| metadata.is_file())
                            .map(|metadata| metadata.len())
                    })
                });

            if let Some(size) = size {
                size_updates.push((*frn, size));
            }
        }

        if size_updates.is_empty() {
            (0usize, (total_size, file_count, folder_count))
        } else {
            let mut vol = handle.write();
            let mut changed = 0usize;
            let mut binary_dirty = false;
            for (frn, size) in size_updates {
                if let Some(record) = vol.records.get_mut(&frn) {
                    if !record.is_dir() && record.size != size {
                        record.size = size;
                        changed += 1;
                        binary_dirty = true;
                        vol.invalidate_totals(frn);
                    }
                }
            }
            if binary_dirty {
                vol.binary_dirty = true;
            }
            let (rt, rfc, rfoldc, _) = match excluded {
                Some(excluded) => vol.folder_tree_summary_excluding(dir_frn, excluded),
                None => crate::mft_reader::folder_size_for_service(&vol, dir_frn),
            };
            (changed, (rt, rfc, rfoldc))
        }
    };

    crate::usn_journal::close_volume(volume);

    if changed_count > 0 {
        eprintln!(
            "[FOLDER-SIZE] refreshed-file-sizes path={} candidates={} changed={} total_gb={:.2} files={} folders={}",
            crate::redact_paths(path),
            candidate_count,
            changed_count,
            refreshed_summary.0 as f64 / 1_073_741_824.0,
            refreshed_summary.1,
            refreshed_summary.2,
        );
        return refreshed_summary;
    }

    if candidate_count > 0 {
        eprintln!(
            "[FOLDER-SIZE] live size refresh no-change path={} candidates={} total_gb={:.2} files={} folders={}",
            crate::redact_paths(path),
            candidate_count,
            total_size as f64 / 1_073_741_824.0,
            file_count,
            folder_count,
        );
    }

    (total_size, file_count, folder_count)
}

pub(super) struct WarmIndexState<'a> {
    pub is_warming: &'a Arc<AtomicBool>,
    pub last_warm_epoch_secs: &'a Arc<AtomicU64>,
}

pub(super) fn handle_client(
    pipe: HANDLE,
    indices: &SharedVolumeIndices,
    indexing_progress: &Arc<IndexingProgress>,
    warming: WarmIndexState<'_>,
    security_policy: &IpcSecurityPolicy,
    volume_lifecycle: &VolumeLifecycle,
    watchdog: &std::sync::mpsc::Sender<super::WatchdogEvent>,
) {
    handle_client_with_verifier(
        pipe,
        indices,
        indexing_progress,
        warming,
        security_policy,
        volume_lifecycle,
        watchdog,
        inspect_file_manager_client,
    );
}

// Dependency injection is internal Rust code, not a protocol option or runtime
// policy switch. The production entry above always supplies the real verifier.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_client_with_verifier(
    pipe: HANDLE,
    indices: &SharedVolumeIndices,
    indexing_progress: &Arc<IndexingProgress>,
    warming: WarmIndexState<'_>,
    security_policy: &IpcSecurityPolicy,
    volume_lifecycle: &VolumeLifecycle,
    watchdog: &std::sync::mpsc::Sender<super::WatchdogEvent>,
    verify: impl FnOnce(HANDLE) -> Result<(), ClientIdentityError>,
) {
    let WarmIndexState {
        is_warming,
        last_warm_epoch_secs,
    } = warming;
    let request_data = match read_message(pipe) {
        Some(data) => data,
        None => return,
    };

    let request: SearchRequest = match decode_message(&request_data) {
        Ok(r) => r,
        Err(e) => {
            // Log the real error internally, send generic message to client
            eprintln!("[IPC] Failed to decode request: {}", e);
            let _ = send_response(pipe, &SearchResponse::Error("Invalid request".to_string()));
            return;
        }
    };

    if let Err(e) = request.validate() {
        eprintln!("[IPC] Request validation failed: {}", e);
        let _ = send_response(pipe, &SearchResponse::Error("Invalid request".to_string()));
        return;
    }

    use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};
    let mode = if matches!(
        request,
        SearchRequest::RegexQuery { .. } | SearchRequest::CountRegexMatches { .. }
    ) {
        SearchMode::Regex
    } else {
        SearchMode::Text
    };

    match request {
        SearchRequest::Ping => {
            let _ = send_response(pipe, &SearchResponse::Pong);
        }
        SearchRequest::GetIndexingDrives => {
            super::indexing_drives::handle_get(pipe, volume_lifecycle);
        }
        SearchRequest::SetIndexingDrives { selection } => {
            super::indexing_drives::handle_set(pipe, volume_lifecycle, selection);
        }
        SearchRequest::WarmIndex => {
            if !require_trusted_metadata_client(pipe, "WarmIndex") {
                return;
            }

            // Respond immediately so the client is not blocked.
            let _ = send_response(pipe, &SearchResponse::WarmStarted);

            // SEC: Cooldown to prevent DoS via repeated WarmIndex requests.
            // If a warm completed within the last 60 seconds, skip.
            let now_epoch = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let last_warm = last_warm_epoch_secs.load(Ordering::Relaxed);
            if now_epoch.saturating_sub(last_warm) < WARM_COOLDOWN_SECS {
                return;
            }

            // Only spawn the warming thread if one is not already running.
            if is_warming
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::Relaxed)
                .is_ok()
            {
                let indices_clone = indices.clone();
                let warming_flag = is_warming.clone();
                let warm_epoch = last_warm_epoch_secs.clone();
                let spawn_result =
                    std::thread::Builder::new()
                        .name("warm-index".into())
                        .spawn(move || {
                            let _active_operation =
                                crate::memory_trim::begin_active_operation("index warmup");
                            struct WarmGuard(Arc<AtomicBool>);
                            impl Drop for WarmGuard {
                                fn drop(&mut self) {
                                    self.0.store(false, Ordering::SeqCst);
                                }
                            }

                            let _guard = WarmGuard(Arc::clone(&warming_flag));

                            eprintln!("[IPC] WarmIndex: warming in-memory index...");
                            let start = std::time::Instant::now();
                            {
                                let handles = volume_indices::snapshot_handles(&indices_clone);
                                let mut touched = 0u64;
                                for handle in &handles {
                                    let vol = handle.read();
                                    vol.names.for_each_slice(|arena_slice| {
                                        for chunk in arena_slice.chunks(4096) {
                                            black_box(&chunk[0]);
                                        }
                                    });
                                    touched += vol.records.len() as u64;
                                }
                                eprintln!(
                                    "[IPC] WarmIndex: touched {} records in {:.2}s",
                                    touched,
                                    start.elapsed().as_secs_f64()
                                );
                            }
                            // Record completion timestamp for cooldown.
                            let done_epoch = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_secs();
                            warm_epoch.store(done_epoch, Ordering::Relaxed);
                        });

                if let Err(error) = spawn_result {
                    is_warming.store(false, Ordering::SeqCst);
                    eprintln!("[IPC] WarmIndex spawn failed: {}", error);
                }
            }
        }
        SearchRequest::GetStatus => {
            // REGRESSION NOTE: The app treats repeated GetStatus authorization
            // failures as a service outage and stops dispatching global search.
            // Keep trusted_file_manager_client compatible with SCM/LocalSystem;
            // a policy change here affects search and folder sizes, not just UI
            // status metadata.
            if !require_trusted_metadata_client(pipe, "GetStatus") {
                return;
            }

            let handles = volume_indices::snapshot_handles(indices);
            // Reports (and starts) the preparation of this client's folder
            // access scope, which folder sizes wait for.
            let client = ClientToken::from_pipe(pipe).ok();
            let status = build_status_response(
                &handles,
                indexing_progress,
                security_policy,
                client.as_ref(),
            );

            let _ = send_response(pipe, &SearchResponse::Status(status));
        }
        SearchRequest::Query {
            text,
            filter,
            cursor,
            limit,
        }
        | SearchRequest::RegexQuery {
            text,
            filter,
            cursor,
            limit,
        } => {
            super::search_requests::handle_query(
                pipe,
                volume_lifecycle,
                verify,
                SearchPattern { text: &text, mode },
                filter,
                None,
                cursor,
                limit,
            );
        }
        SearchRequest::SubtreeQuery {
            text,
            root,
            filter,
            cursor,
            limit,
        } => {
            super::search_requests::handle_query(
                pipe,
                volume_lifecycle,
                verify,
                SearchPattern { text: &text, mode },
                filter,
                Some(&root),
                cursor,
                limit,
            );
        }
        SearchRequest::CountMatches { text, filter }
        | SearchRequest::CountRegexMatches { text, filter } => {
            super::search_requests::handle_count(
                pipe,
                volume_lifecycle,
                verify,
                SearchPattern { text: &text, mode },
                filter,
            );
        }
        SearchRequest::CheckPathsModified {
            paths,
            threshold_secs,
        } => {
            if !require_index_client(pipe, "CheckPathsModified", None, verify) {
                return;
            }
            let volume_access = volume_lifecycle.acquire_search_access();

            // SEC: Impersonate the connecting client before checking any paths.
            // Without this, any local user could probe modification times of
            // directories they have no read access to (information disclosure).
            let _guard = match PipeImpersonationGuard::new(pipe) {
                Ok(g) => g,
                Err(e) => {
                    eprintln!("[IPC] CheckPathsModified impersonation failed: {}", e);
                    let _ = send_response(
                        pipe,
                        &SearchResponse::Error("Authorization failed".to_string()),
                    );
                    return;
                }
            };

            let threshold_dur = std::time::Duration::from_secs(threshold_secs as u64);
            let now = std::time::Instant::now();

            // ── Snapshot modification times under lock, then release before
            // authorization ── CreateFileW (inside current_client_can_read_path)
            // can block on AV, cloud filters, or FUSE mounts. Holding the
            // RwLock during those calls would block index writers (USN journal
            // incremental updates). Instead we snapshot the cheap index lookups
            // under a short lock and defer the slow I/O authorization to after
            // the lock is released — the same pattern used by
            // collect_authorized_search_page.
            let candidates: Vec<(String, bool)> = {
                paths
                    .iter()
                    .filter_map(|path_str| {
                        let drive_letter = match path_str.chars().next() {
                            Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase(),
                            _ => return None,
                        };
                        let handle = volume_access.find_handle(drive_letter)?;
                        let vol = handle.read();
                        if !matches!(vol.state, IndexState::Ready) {
                            return None;
                        }
                        let frn = vol.resolve_path_to_frn(path_str)?;
                        let &modified_at = vol.dir_modified_at.get(&frn)?;
                        let age = now
                            .checked_duration_since(modified_at)
                            .unwrap_or(std::time::Duration::MAX);
                        Some((path_str.clone(), age <= threshold_dur))
                    })
                    .collect()
            }; // per-volume read locks released here

            // SEC: Verify the client has read access to each candidate path
            // before revealing whether it was recently modified. This runs
            // WITHOUT the index lock held.
            let modified: Vec<String> = candidates
                .into_iter()
                .filter(|(path_str, recently_modified)| {
                    *recently_modified && current_client_can_read_path(path_str)
                })
                .map(|(path_str, _)| path_str)
                .collect();

            let _ = send_response(pipe, &SearchResponse::PathsModified { modified });
        }
        SearchRequest::FolderSize { path } => {
            let drive_letter = match path.chars().next() {
                Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase(),
                _ => {
                    let _ = send_response(pipe, &SearchResponse::Error("Invalid path".to_string()));
                    return;
                }
            };

            let Some(_volume_use) =
                super::volume_access::acquire_one(pipe, volume_lifecycle, drive_letter)
            else {
                return;
            };
            if !require_index_client(pipe, "FolderSize", Some(&path), verify) {
                return;
            }
            // After authorization, so unauthorized clients learn nothing about
            // which drives are indexed.
            if super::indexing_drives::reject_if_disabled(pipe, volume_lifecycle, drive_letter) {
                return;
            }
            let _active_operation =
                crate::memory_trim::begin_active_operation("folder size request");

            // The installed app normally passes the client-image trust check.
            // If LocalSystem cannot inspect the client process, authorization
            // falls back to an impersonated read check for this exact path.
            // A positively rejected image cannot enter that fallback.
            // The impersonation guard is dropped before any index operation.

            // Compute folder size from in-memory index.
            let handle = match volume_indices::find_handle(indices, drive_letter) {
                Some(h) => h,
                None => {
                    crate::startup_trace::query_state(drive_letter, 0, "folder_query_no_index");
                    let _ = send_response(
                        pipe,
                        &SearchResponse::Error("Volume not indexed".to_string()),
                    );
                    return;
                }
            };

            let (indexed_frn, has_pending_refreshes) = {
                let vol = handle.read();
                if !matches!(vol.state, IndexState::Ready) {
                    crate::startup_trace::query_state(
                        drive_letter,
                        1,
                        "folder_query_volume_not_ready",
                    );
                    drop(vol);
                    let _ =
                        send_response(pipe, &SearchResponse::Error("Volume not ready".to_string()));
                    return;
                }
                if !vol.sizes_loaded {
                    crate::startup_trace::query_state(
                        drive_letter,
                        2,
                        "folder_query_sizes_not_loaded",
                    );
                    let error = sizes_not_loaded_error(&vol);
                    drop(vol);
                    let _ = send_response(pipe, &SearchResponse::Error(error.to_string()));
                    return;
                }
                if vol.journal_refresh_in_progress {
                    crate::startup_trace::query_state(
                        drive_letter,
                        3,
                        "folder_query_journal_pending",
                    );
                    drop(vol);
                    let _ = send_response(
                        pipe,
                        &SearchResponse::Error("Index refresh pending".to_string()),
                    );
                    return;
                }
                // Capture whether there are pending size refreshes while we hold the
                // read lock. This is passed to repair_suspicious_zero_folder_size to
                // decide whether to repair partial-zero subtrees (post-restart race).
                let has_pending = vol.has_pending_size_refreshes();
                (vol.resolve_path_to_frn(&path), has_pending)
            };

            // SEC: answer only for what this client may list. The index is
            // built as LocalSystem and also covers other users' folders.
            let size_scope = match FolderSizeScope::new(pipe, &handle, drive_letter, &path) {
                Ok(scope) => scope,
                Err(error) => {
                    let _ = send_response(pipe, &SearchResponse::Error(error.to_string()));
                    return;
                }
            };

            // SECURITY/COMPATIBILITY REGRESSION NOTE:
            // This order is intentional and both contexts are required.
            // System-owned folders such as C:\PerfLogs may be readable only by
            // LocalSystem, while private folders such as the app's thumbnails,
            // cache, and state directories may grant access only to the user.
            // Service-only validation broke private folders; client-only
            // validation broke protected system folders. Do not reorder or
            // collapse this fallback without testing both classes through the
            // installed SCM service. No index operation runs impersonated.
            let live_directory = live_directory::inspect_with_fallback(
                || live_directory::inspect(&path),
                || {
                    let _guard =
                        PipeImpersonationGuard::new(pipe).map_err(LiveCheckError::other)?;
                    live_directory::inspect(&path)
                },
            );
            let result = match live_directory::plan_lookup(indexed_frn, live_directory) {
                LiveLookup::Empty { frn, replaced } => {
                    if let Some(indexed_frn) = replaced {
                        eprintln!(
                            "[FOLDER-SIZE] live replacement is empty path={} indexed_frn={} live_frn={}",
                            crate::redact_paths(&path),
                            indexed_frn,
                            frn,
                        );
                    }
                    size_scope
                        .excluded_for(frn)
                        .map(|excluded| (frn, (0, 0, 0, 0), excluded))
                }
                LiveLookup::Indexed(frn) => size_scope.excluded_for(frn).and_then(|excluded| {
                    let vol = handle.read();
                    indexed_folder_summary(&vol, frn, excluded.as_deref())
                        .map(|summary| (frn, summary, excluded))
                }),
                LiveLookup::LiveFrn { frn, is_reparse } => size_scope.excluded_for(frn).and_then(|excluded| {
                    let vol = handle.read();
                    if !matches!(vol.state, IndexState::Ready) {
                        Err("Volume not ready")
                    } else if !vol.sizes_loaded {
                        Err(sizes_not_loaded_error(&vol))
                    } else {
                        match vol.records.get(&frn) {
                            Some(record) if record.is_dir() => {
                                eprintln!(
                                    "[FOLDER-SIZE] resolved via live FRN fallback path={} frn={}",
                                    crate::redact_paths(&path),
                                    frn,
                                );
                                indexed_folder_summary(&vol, frn, excluded.as_deref())
                                    .map(|summary| (frn, summary, excluded))
                            }
                            Some(_) => Err("Path resolved to non-directory record"),
                            None => {
                                drop(vol);
                                match repair_missing_live_directory_record(
                                    &handle,
                                    &path,
                                    frn,
                                    is_reparse,
                                    excluded.as_deref(),
                                ) {
                                    Ok((frn, summary)) => {
                                        eprintln!(
                                                "[FOLDER-SIZE] repaired missing live directory record path={} frn={}",
                                                crate::redact_paths(&path),
                                                frn,
                                            );
                                        Ok((frn, summary, excluded))
                                    }
                                    Err(error) => Err(error),
                                }
                            }
                        }
                    }
                }),
                LiveLookup::Rejected { reason, detail } => {
                    if let Some(detail) = detail {
                        eprintln!(
                            "[FOLDER-SIZE] live validation failed path={} reason={}",
                            crate::redact_paths(&path),
                            crate::redact_paths(&detail),
                        );
                    }
                    Err(reason)
                }
            };

            match result {
                Ok((dir_frn, summary, excluded)) => {
                    crate::startup_trace::query_state(drive_letter, 4, "folder_query_succeeded");
                    let (total_size, file_count, folder_count) = repair_suspicious_zero_folder_size(
                        &handle,
                        drive_letter,
                        &path,
                        dir_frn,
                        summary,
                        has_pending_refreshes,
                        excluded.as_deref(),
                    );
                    eprintln!(
                        "[FOLDER-SIZE] responding path={} total_gb={:.2} files={} folders={}",
                        crate::redact_paths(&path),
                        total_size as f64 / 1_073_741_824.0,
                        file_count,
                        folder_count,
                    );
                    let _ = send_response(
                        pipe,
                        &SearchResponse::FolderSize {
                            path,
                            total_size,
                            file_count,
                            folder_count,
                        },
                    );
                }
                Err(e) => {
                    eprintln!(
                        "[FOLDER-SIZE] error path={} reason={}",
                        crate::redact_paths(&path),
                        e,
                    );
                    let _ = send_response(pipe, &SearchResponse::Error(e.to_string()));
                }
            }
        }
        SearchRequest::GetDriveHealth {
            drive_letter,
            background,
        } => {
            if !require_trusted_metadata_client(pipe, "GetDriveHealth") {
                return;
            }

            let drive_letter = drive_letter.to_ascii_uppercase();
            let Some(volume_use) =
                super::volume_access::acquire_one(pipe, volume_lifecycle, drive_letter)
            else {
                return;
            };

            match crate::drive_health::query(drive_letter, background, volume_use) {
                Ok(snapshot) => {
                    let _ = send_response(pipe, &SearchResponse::DriveHealth(Box::new(snapshot)));
                }
                Err(error) => {
                    eprintln!(
                        "[DRIVE-HEALTH] query failed for {}: {}",
                        drive_letter.to_ascii_uppercase(),
                        crate::redact_paths(&error),
                    );
                    let response = if error == "another drive health query is still active"
                        || error == "drive health query timed out"
                    {
                        mtt_search_protocol::DRIVE_HEALTH_RETRY_LATER_ERROR.to_string()
                    } else {
                        "Drive health unavailable".to_string()
                    };
                    let _ = send_response(pipe, &SearchResponse::Error(response));
                }
            }
        }
        SearchRequest::DiskAnalysis { drive_letter } => {
            let drive_letter = drive_letter.to_ascii_uppercase();
            if !require_trusted_metadata_client(pipe, "DiskAnalysis") {
                return;
            }
            if super::indexing_drives::reject_if_disabled(pipe, volume_lifecycle, drive_letter) {
                return;
            }
            let Some(_volume_use) =
                super::volume_access::acquire_one(pipe, volume_lifecycle, drive_letter)
            else {
                return;
            };
            let _ = watchdog.send(super::WatchdogEvent::Extend(
                std::time::Duration::from_secs(140),
            ));
            let _active_operation =
                crate::memory_trim::begin_active_operation("disk analysis request");

            let handle = match volume_indices::find_handle(indices, drive_letter) {
                Some(h) => h,
                None => {
                    let _ = send_response(
                        pipe,
                        &SearchResponse::Error("Volume not indexed".to_string()),
                    );
                    return;
                }
            };

            let _snapshot_permit = match crate::disk_analysis::try_acquire_snapshot() {
                Ok(permit) => permit,
                Err(error) => {
                    let _ = send_response(pipe, &SearchResponse::Error(error));
                    return;
                }
            };
            let _memory_permit = match crate::volume_indexers::try_begin_index_build() {
                Some(permit) => permit,
                None => {
                    let _ = send_response(
                        pipe,
                        &SearchResponse::Error(
                            mtt_search_protocol::DISK_ANALYSIS_BUSY_ERROR.to_string(),
                        ),
                    );
                    return;
                }
            };

            // SEC: the index covers every user's folders; send only what this
            // client can list.
            let scope = match ClientToken::from_pipe(pipe)
                .map_err(|error| {
                    eprintln!("[IPC] DiskAnalysis client token unavailable: {error}");
                    "Authorization failed"
                })
                .and_then(|client| access_scope::scope_for(&client, &handle, drive_letter))
            {
                Ok(scope) => scope,
                Err(error) => {
                    let _ = send_response(pipe, &SearchResponse::Error(error.to_string()));
                    return;
                }
            };
            let excluded = match &scope {
                ClientScope::Full => None,
                ClientScope::Restricted(restricted) => Some(restricted.as_ref()),
            };
            match crate::disk_analysis::build_snapshot(&handle, excluded) {
                Ok(snapshot) => {
                    let _ = send_response(pipe, &SearchResponse::DiskAnalysis(Box::new(snapshot)));
                }
                Err(error) => {
                    let _ = send_response(pipe, &SearchResponse::Error(error));
                }
            }
        }
    }
}

fn build_status_response(
    handles: &[VolumeIndexHandle],
    indexing_progress: &IndexingProgress,
    security_policy: &IpcSecurityPolicy,
    client: Option<&ClientToken>,
) -> IndexStatusInfo {
    let mut volume_map = BTreeMap::<char, VolumeStatus>::new();
    // SEC: Return only the executable basename, never the full path. Exposing
    // the install directory to any pipe client leaks layout details that aid
    // PATH/DLL hijacking and reconnaissance.
    let service_executable_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "<unknown>".to_string());
    let progress_snapshot = indexing_progress.snapshot();

    if security_policy.redact_status_metrics {
        for progress in progress_snapshot {
            volume_map.insert(
                progress.drive_letter,
                VolumeStatus {
                    drive_letter: progress.drive_letter,
                    state: "redacted".to_string(),
                    files_indexed: 0,
                    phase: "redacted".to_string(),
                    phase_progress: None,
                    phase_total: None,
                    sizes_loading: false,
                    access_scope_progress: None,
                },
            );
        }
        for handle in handles {
            let vol = handle.read();
            volume_map.insert(
                vol.drive_letter,
                VolumeStatus {
                    drive_letter: vol.drive_letter,
                    state: "redacted".to_string(),
                    files_indexed: 0,
                    phase: "redacted".to_string(),
                    phase_progress: None,
                    phase_total: None,
                    sizes_loading: false,
                    access_scope_progress: None,
                },
            );
        }
    } else {
        for progress in progress_snapshot {
            volume_map.insert(progress.drive_letter, progress);
        }
        for handle in handles {
            // Before the read guard below: preparing() takes its own lock.
            let scope_preparing =
                client.is_some_and(|client| access_scope::scope_preparing(client, handle));
            let vol = handle.read();
            let count = vol.records.len() as u64;
            let next_status = VolumeStatus {
                drive_letter: vol.drive_letter,
                state: match &vol.state {
                    IndexState::NotStarted => "not_started".to_string(),
                    IndexState::Scanning => "scanning".to_string(),
                    IndexState::Ready => "ready".to_string(),
                    // SEC: Redact internal error details to prevent information leakage
                    // (filesystem paths, driver names, OS error codes). Log the real
                    // error server-side for diagnostics.
                    IndexState::Error(e) => {
                        eprintln!(
                            "[IPC] Volume {} status error (redacted from client): {}",
                            vol.drive_letter, e
                        );
                        "error".to_string()
                    }
                },
                files_indexed: count,
                phase: match &vol.state {
                    IndexState::NotStarted => "not_started".to_string(),
                    IndexState::Scanning => "scanning".to_string(),
                    IndexState::Ready => "ready".to_string(),
                    IndexState::Error(_) => "error".to_string(),
                },
                phase_progress: None,
                phase_total: None,
                // Only USN volumes load sizes from the MFT; volumes indexed by
                // a file system walk (journal id 0) never set `sizes_loaded`.
                // After a failed load nothing is loading until its scheduled
                // retry starts reading again.
                sizes_loading: matches!(vol.state, crate::file_index::IndexState::Ready)
                    && vol.journal_id != 0
                    && !vol.sizes_loaded
                    && !vol.size_load_failed,
                access_scope_progress: scope_preparing
                    .then(|| access_scope::security_id_progress(&vol).unwrap_or((0, 0))),
            };

            match volume_map.get_mut(&vol.drive_letter) {
                Some(existing) if existing.state == "scanning" && next_status.state == "ready" => {
                    existing.files_indexed = existing.files_indexed.max(next_status.files_indexed);
                }
                _ => {
                    volume_map.insert(vol.drive_letter, next_status);
                }
            }
        }
    }

    let volumes = volume_map.into_values().collect::<Vec<_>>();
    let total_indexed = volumes.iter().map(|volume| volume.files_indexed).sum();

    IndexStatusInfo {
        volumes,
        total_files_indexed: total_indexed,
        service_executable_path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_index::{IndexState, VolumeIndex};
    use crate::volume_indices::handle_from;

    fn make_volume(drive_letter: char, records_len: usize, state: IndexState) -> VolumeIndex {
        let mut index = VolumeIndex::empty(drive_letter);
        index.state = state;
        for i in 0..records_len {
            index.insert_record(i as u64 + 1, "sample.txt", 0, false, false);
        }
        index
    }

    fn make_handles(volumes: Vec<VolumeIndex>) -> Vec<VolumeIndexHandle> {
        volumes.into_iter().map(handle_from).collect()
    }

    #[test]
    fn healthy_small_folder_does_not_trigger_live_repair() {
        assert!(!super::folder_size_needs_repair(1_024, 8, 0, false));
        assert!(!super::folder_size_needs_repair(1_024, 8, 4, false));
    }

    #[test]
    fn inconsistent_folder_summary_triggers_live_repair() {
        assert!(super::folder_size_needs_repair(0, 1, 1, false));
        assert!(super::folder_size_needs_repair(1_024, 20, 1, true));
        assert!(super::folder_size_needs_repair(1_024, 20, 5, true));
        assert!(!super::folder_size_needs_repair(1_024, 20, 4, false));
    }

    #[test]
    fn live_directory_repair_inserts_missing_index_record() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        index.sizes_loaded = true;
        assert!(index.insert_record(10, "Users", 5, true, false));
        assert!(index.insert_record(11, "user", 10, true, false));
        assert!(index.insert_record(12, "OneDrive", 11, true, false));
        assert!(index.insert_record(13, "Documents", 12, true, false));
        assert!(index.insert_record(101, "Config", 200, false, false));

        let handle = handle_from(index);
        let repaired = super::repair_missing_live_directory_record(
            &handle,
            r"C:\Users\user\OneDrive\Documents\Project",
            200,
            true,
            None,
        )
        .expect("repair should insert the missing directory");

        let (repaired_frn, (total_size, file_count, folder_count, _zero_size_count)) = repaired;
        assert_eq!(repaired_frn, 200);
        assert_eq!(total_size, 0);
        assert_eq!(file_count, 1);
        assert_eq!(folder_count, 0);
        let vol = handle.read();
        let record = vol.records.get(&200).expect("directory record inserted");
        assert!(record.is_dir());
        assert_eq!(
            vol.resolve_path_to_frn(r"C:\Users\user\OneDrive\Documents\Project"),
            Some(200)
        );
        assert!(vol.reparse_points.contains(&200));
    }

    #[test]
    fn status_response_keeps_existing_behavior_by_default() {
        let indices = make_handles(vec![
            make_volume('C', 2, IndexState::Ready),
            make_volume('D', 1, IndexState::Scanning),
        ]);
        let progress = IndexingProgress::new();
        let policy = IpcSecurityPolicy {
            redact_status_metrics: false,
        };

        let status = build_status_response(&indices, &progress, &policy, None);
        assert_eq!(status.total_files_indexed, 3);
        assert_eq!(status.volumes.len(), 2);
        assert_eq!(status.volumes[0].files_indexed, 2);
        assert_eq!(status.volumes[1].state, "scanning");
    }

    #[test]
    fn only_usn_volumes_report_sizes_loading() {
        let mut usn = make_volume('C', 1, IndexState::Ready);
        usn.journal_id = 7;
        let walked = make_volume('E', 1, IndexState::Ready);
        let mut failed = make_volume('F', 1, IndexState::Ready);
        failed.journal_id = 8;
        failed.size_load_failed = true;
        let indices = make_handles(vec![usn, walked, failed]);
        let policy = IpcSecurityPolicy {
            redact_status_metrics: false,
        };

        let status = build_status_response(&indices, &IndexingProgress::new(), &policy, None);
        assert!(status.volumes[0].sizes_loading);
        assert!(!status.volumes[1].sizes_loading);
        assert!(
            !status.volumes[2].sizes_loading,
            "a failed load is not loading"
        );
    }

    #[test]
    fn failed_size_load_is_reported_apart_from_loading() {
        let loading = make_volume('C', 1, IndexState::Ready);
        let mut failed = make_volume('F', 1, IndexState::Ready);
        failed.size_load_failed = true;
        assert_eq!(sizes_not_loaded_error(&loading), "Sizes not loaded");
        assert_eq!(sizes_not_loaded_error(&failed), "Sizes unavailable");
    }

    #[test]
    fn status_response_redacts_when_policy_enabled() {
        let indices = make_handles(vec![
            make_volume('C', 2, IndexState::Ready),
            make_volume('D', 1, IndexState::Error("io".to_string())),
        ]);
        let progress = IndexingProgress::new();
        let policy = IpcSecurityPolicy {
            redact_status_metrics: true,
        };

        let status = build_status_response(&indices, &progress, &policy, None);
        assert_eq!(status.total_files_indexed, 0);
        assert_eq!(status.volumes.len(), 2);
        assert_eq!(status.volumes[0].state, "redacted");
        assert_eq!(status.volumes[0].files_indexed, 0);
        assert_eq!(status.volumes[1].state, "redacted");
    }

    #[test]
    fn status_response_includes_inflight_volume_progress() {
        let indices = make_handles(vec![make_volume('C', 2, IndexState::Ready)]);
        let progress = IndexingProgress::new();
        let policy = IpcSecurityPolicy {
            redact_status_metrics: false,
        };

        progress.update('D', "scanning", 3, "filesystem_scan", Some(7), None);

        let status = build_status_response(&indices, &progress, &policy, None);
        assert_eq!(status.total_files_indexed, 5);
        assert_eq!(status.volumes.len(), 2);
        assert!(status
            .volumes
            .iter()
            .any(|volume| volume.drive_letter == 'D'
                && volume.state == "scanning"
                && volume.files_indexed == 3
                && volume.phase_progress == Some(7)));
    }

    #[test]
    fn status_response_does_not_count_phase_progress_as_indexed_items() {
        let indices = make_handles(vec![make_volume('C', 4, IndexState::Ready)]);
        let progress = IndexingProgress::new();
        let policy = IpcSecurityPolicy {
            redact_status_metrics: false,
        };

        progress.update(
            'D',
            "scanning",
            12,
            "scanning_mft",
            Some(9_000),
            Some(20_000),
        );

        let status = build_status_response(&indices, &progress, &policy, None);

        assert_eq!(status.total_files_indexed, 16);
        let volume = status
            .volumes
            .iter()
            .find(|volume| volume.drive_letter == 'D')
            .expect("in-flight volume should be present");
        assert_eq!(volume.files_indexed, 12);
        assert_eq!(volume.phase_progress, Some(9_000));
        assert_eq!(volume.phase_total, Some(20_000));
    }

    #[test]
    fn status_response_keeps_indexed_count_when_phase_changes() {
        let indices = make_handles(Vec::new());
        let progress = IndexingProgress::new();
        let policy = IpcSecurityPolicy {
            redact_status_metrics: false,
        };

        progress.update(
            'D',
            "scanning",
            37,
            "scanning_mft",
            Some(10_000),
            Some(20_000),
        );
        let scanning_status = build_status_response(&indices, &progress, &policy, None);

        progress.update('D', "scanning", 37, "persisting_sqlite", Some(0), Some(37));
        let persisting_status = build_status_response(&indices, &progress, &policy, None);

        assert_eq!(scanning_status.total_files_indexed, 37);
        assert_eq!(persisting_status.total_files_indexed, 37);
        assert_eq!(persisting_status.volumes[0].files_indexed, 37);
        assert_eq!(persisting_status.volumes[0].phase_progress, Some(0));
        assert_eq!(persisting_status.volumes[0].phase_total, Some(37));
    }
}
