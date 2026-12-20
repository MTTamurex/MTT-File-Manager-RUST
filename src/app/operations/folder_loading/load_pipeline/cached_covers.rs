//! Restore cover hints on the folder loader, before visible slots request artwork.
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::app_state_db::{AppStateDb, FolderCoverReadOutcome};

pub(super) fn attach(db: &AppStateDb, entries: &mut [FileEntry]) {
    let folders: Vec<_> = entries
        .iter()
        .filter(|item| item.is_dir && !item.is_archive() && item.folder_cover.is_none())
        .map(|item| item.path.clone())
        .collect();
    if folders.is_empty() {
        return;
    }
    // Never delay a memory-cached listing behind a writer. Missing/busy
    // results still take the ordinary visible-only cover discovery path.
    if let FolderCoverReadOutcome::Completed(mut covers) = db.try_get_folder_covers(&folders) {
        for entry in entries {
            if let Some(cover) = covers.remove(&entry.path) {
                if crate::app::init_workers::can_restore_folder_cover(&entry.path, &cover) {
                    entry.folder_cover = Some(cover);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_entry::SyncStatus;
    use std::path::PathBuf;

    #[test]
    fn folder_preview_listing_restores_known_covers_without_source_access() {
        let db = AppStateDb::new_in_memory().unwrap();
        let mut entries = ["known", "missing", "check-ts", "file.jpg"].map(|name| FileEntry {
            path: PathBuf::from(name),
            name: name.into(),
            is_dir: name != "file.jpg",
            size: 0,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        });
        let cover = entries[0].path.join("cover.jpg");
        db.set_folder_cover(&entries[0].path, &cover);
        db.set_folder_cover(&entries[2].path, &entries[2].path.join("file.ts"));
        db.set_folder_cover(&entries[3].path, &cover);
        attach(&db, &mut entries);
        assert_eq!(entries[0].folder_cover.as_ref(), Some(&cover));
        assert!(entries[1..].iter().all(|item| item.folder_cover.is_none()));
    }
}
