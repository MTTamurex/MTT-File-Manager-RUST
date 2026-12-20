//! Tell a folder that is gone apart from one that is only unreachable.
use crate::infrastructure::onedrive::{is_cloud_sync_path, onedrive_metadata, IoTimeoutResult};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// A file, or a folder deleted from a reachable parent, has no cover. A
/// removed drive or an offline share fails the same way but stays retryable:
/// its saved cover must survive until the folder can be read again.
pub(super) fn settle(
    folder: &Path,
    scan: io::Result<Option<PathBuf>>,
) -> io::Result<Option<PathBuf>> {
    match scan {
        Err(error) if may_be_gone(folder, error.kind()) && no_longer_a_folder(folder) => Ok(None),
        scan => scan,
    }
}

fn may_be_gone(folder: &Path, kind: ErrorKind) -> bool {
    match kind {
        ErrorKind::NotFound | ErrorKind::NotADirectory => true,
        // Cloud enumeration reports every failure as `Other`.
        ErrorKind::Other => is_cloud_sync_path(folder),
        // A locked file or a denied folder is still there.
        _ => false,
    }
}

/// std converts these paths to the `\\?\` form, so a folder past MAX_PATH
/// is not mistaken for a missing one. Cloud lookups keep their timeout.
fn no_longer_a_folder(folder: &Path) -> bool {
    match onedrive_metadata(folder) {
        IoTimeoutResult::Ok(metadata) => !metadata.is_dir(),
        IoTimeoutResult::Err(ErrorKind::NotFound) => folder.parent().is_some_and(|parent| {
            matches!(onedrive_metadata(parent), IoTimeoutResult::Ok(metadata) if metadata.is_dir())
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::try_find_folder_preview_item;

    #[test]
    fn folder_preview_scan_has_no_cover_for_a_file_or_a_deleted_folder() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("archive.zip");
        std::fs::write(&archive, b"archive").unwrap();
        let deleted = dir.path().join("deleted");
        for path in [&archive, &deleted] {
            assert_eq!(try_find_folder_preview_item(path).unwrap(), None);
        }
        // Like a removed drive, an unreachable parent keeps the error.
        assert!(try_find_folder_preview_item(&deleted.join("child")).is_err());
    }

    #[test]
    fn folder_preview_long_path_keeps_a_transient_error_until_it_is_deleted() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        // The parent stays below MAX_PATH while the folder itself exceeds it.
        let base = dir.path().as_os_str().len() + 1;
        let parent = dir
            .path()
            .join("p".repeat(240usize.saturating_sub(base).clamp(1, 200)));
        let folder = parent.join("f".repeat(40));
        assert!(folder.as_os_str().len() > 260);
        std::fs::create_dir_all(&folder).unwrap();
        let stream = folder.join("recording.ts");
        std::fs::write(&stream, b"pending").unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&stream)
            .unwrap();
        assert!(try_find_folder_preview_item(&folder).is_err());
        drop(lock);
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(try_find_folder_preview_item(&folder).unwrap(), None);
    }
}
