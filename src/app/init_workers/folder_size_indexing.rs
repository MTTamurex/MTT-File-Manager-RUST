//! Folder sizes on NTFS drives whose indexing the user can turn off.
//!
//! The service index answers when the drive is indexed. A drive with indexing
//! off, or turned back on and still being rebuilt, uses the local scan.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::infrastructure::indexing_drives;

/// Error of [`query`] telling the caller to use the local scan.
pub(super) const USE_LOCAL_SCAN: &str = "use local folder size scan";

type Sizes = (u64, u64, u64);

/// Folder size from the service, or `Err(USE_LOCAL_SCAN)` when the index of
/// the drive cannot serve it. `query_with_retry` is the normal service query.
pub(super) fn query(
    path: &Path,
    cancel: &Arc<AtomicBool>,
    query_with_retry: impl FnOnce(&Path, &Arc<AtomicBool>) -> Result<Sizes, String>,
) -> Result<Sizes, String> {
    if indexing_drives::is_reindexing_for_path(path) {
        // One attempt: waiting for a whole drive to be indexed again would
        // leave the size empty, the local scan answers now.
        return match crate::infrastructure::global_search::folder_size(path) {
            Ok(sizes) => {
                indexing_drives::finish_reindex_for_path(path);
                Ok(sizes)
            }
            Err(error) => {
                note_disabled(path, &error);
                log::debug!("[FOLDER-SIZE] Index being rebuilt, local scan: {error}");
                Err(USE_LOCAL_SCAN.to_string())
            }
        };
    }
    match query_with_retry(path, cancel) {
        Err(error) if note_disabled(path, &error) => Err(USE_LOCAL_SCAN.to_string()),
        result => result,
    }
}

/// The service refused the folder because its drive has indexing off, which
/// the app's copy of the setting did not know yet. Records it so the next
/// requests go straight to the local scan.
fn note_disabled(path: &Path, error: &str) -> bool {
    if error != mtt_search_protocol::DRIVE_INDEXING_DISABLED {
        return false;
    }
    indexing_drives::mark_disabled_for_path(path);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_drive_refusal_switches_to_local_scan_and_other_errors_pass_through() {
        let cancel = Arc::new(AtomicBool::new(false));
        let path = Path::new(r"Q:\folder");

        let refused = query(path, &cancel, |_, _| {
            Err(mtt_search_protocol::DRIVE_INDEXING_DISABLED.to_string())
        });
        assert_eq!(refused, Err(USE_LOCAL_SCAN.to_string()));
        assert!(indexing_drives::is_disabled_for_path(path));

        let failed = query(path, &cancel, |_, _| Err("Volume not indexed".to_string()));
        assert_eq!(failed, Err("Volume not indexed".to_string()));
        assert_eq!(query(path, &cancel, |_, _| Ok((1, 2, 3))), Ok((1, 2, 3)));
    }
}
