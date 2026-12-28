//! Shell's permanent removal of a bin entry deletes its data but leaves its
//! index file behind: hidden from the bin, yet still holding the deleted
//! item's name and original path. Remove it once the data is confirmed gone.
use super::entries;
use crate::infrastructure::delete_engine::recycle::direct;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Runs after a permanent removal of bin data entries (`$R…`), then tells
/// Shell which bins changed. Entries that remain are left alone.
pub(crate) fn settle<'a>(data: impl Iterator<Item = &'a Path>) {
    settle_tracked(data.map(|data| (data, false)));
}

/// A direct removal may already have disposed of its index by handle.
/// Notify Shell for those bins without touching the record name again.
pub(crate) fn settle_tracked<'a>(data: impl Iterator<Item = (&'a Path, bool)>) {
    let (removed, bins) = remove_index_files(data);
    for bin in &bins {
        direct::bin_changed(bin);
    }
    if !bins.is_empty() {
        direct::bin_icon_changed();
    }
    // Aggregate counts only: never names or paths.
    log::debug!(
        "[RecycleBin] Removed {removed} index files left by permanent removal in {} bins",
        bins.len()
    );
}

/// Removes the index file of every entry whose data is confirmed absent and
/// returns how many were removed plus the bins of the removed entries. An
/// entry whose data remains or cannot be read keeps its index file.
fn remove_index_files<'a>(
    data: impl Iterator<Item = (&'a Path, bool)>,
) -> (usize, HashSet<PathBuf>) {
    let mut removed = 0;
    let mut bins = HashSet::new();
    for (data, index_handled) in data {
        if index_handled {
            if let Some(bin) = data.parent() {
                bins.insert(bin.to_path_buf());
            }
            continue;
        }
        let gone = std::fs::symlink_metadata(data)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        let Some(index) = entries::index_file(data).filter(|_| gone) else {
            continue;
        };
        if let Some(bin) = data.parent() {
            bins.insert(bin.to_path_buf());
        }
        if std::fs::remove_file(index).is_ok() {
            removed += 1;
        }
    }
    (removed, bins)
}

#[cfg(test)]
mod tests {
    use super::remove_index_files;
    use crate::infrastructure::windows::recycle_bin::purge;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_new_index_written_before_its_data_survives_final_cleanup() {
        for had_index in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("$RFILE.tmp");
            let index = dir.path().join("$IFILE.tmp");
            std::fs::write(&data, b"data").unwrap();
            if had_index {
                std::fs::write(&index, b"old").unwrap();
            }
            let result = purge::remove_entry(&data, &|| false, &AtomicBool::default()).unwrap();
            let purge::Removal::Gone { index_handled } = result else {
                panic!("data should already be gone");
            };
            assert!(!index.try_exists().unwrap());
            // Recycling writes the new index before moving its data into place.
            std::fs::write(&index, b"new").unwrap();
            let (removed, bins) =
                remove_index_files(std::iter::once((data.as_path(), index_handled)));
            assert_eq!(removed, 0);
            assert!(bins.contains(dir.path()));
            assert_eq!(std::fs::read(index).unwrap(), b"new");
        }
    }

    #[test]
    fn a_busy_index_is_still_cleaned_up_when_released_after_the_purge() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("$RFILE.tmp");
        let index = dir.path().join("$IFILE.tmp");
        std::fs::write(&data, b"data").unwrap();
        std::fs::write(&index, b"index").unwrap();
        let reader = std::fs::File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&index)
            .unwrap();
        let result = purge::remove_entry(&data, &|| false, &AtomicBool::default()).unwrap();
        let purge::Removal::Gone { index_handled } = result else {
            panic!("only the index was busy");
        };
        drop(reader);
        assert!(index.try_exists().unwrap());
        let (removed, _) = remove_index_files(std::iter::once((data.as_path(), index_handled)));
        assert_eq!(removed, 1);
        assert!(!index.try_exists().unwrap());
    }

    #[test]
    fn only_index_files_of_removed_entries_are_removed() {
        let directory = tempfile::tempdir().unwrap();
        let bin = directory.path();
        let file = |name: &str| {
            std::fs::write(bin.join(name), b"x").unwrap();
            bin.join(name)
        };
        let remaining = file("$RKEPT.txt");
        let kept_index = file("$IKEPT.txt");
        let removed_index = file("$IGONE.txt");
        let gone = bin.join("$RGONE.txt");
        let without_index = bin.join("$RNOINDEX.txt");
        let not_an_entry = bin.join("file.txt");
        let unrelated_index = file("$IOTHER.txt");

        let data = [
            remaining.as_path(),
            gone.as_path(),
            without_index.as_path(),
            not_an_entry.as_path(),
        ];
        let (removed, bins) = remove_index_files(data.into_iter().map(|data| (data, false)));
        assert_eq!(removed, 1);
        assert!(!removed_index.exists());
        assert!(kept_index.exists() && remaining.exists() && unrelated_index.exists());
        // A removed entry's bin changed even when its index file was already gone.
        assert_eq!(
            bins.into_iter().collect::<Vec<_>>(),
            vec![bin.to_path_buf()]
        );
    }

    #[test]
    fn a_directory_in_place_of_an_index_file_is_left_alone() {
        let directory = tempfile::tempdir().unwrap();
        let index = directory.path().join("$IGONE");
        std::fs::create_dir(&index).unwrap();
        let data = directory.path().join("$RGONE");
        let (removed, _) = remove_index_files(std::iter::once((data.as_path(), false)));
        assert_eq!(removed, 0);
        assert!(index.is_dir());
    }
}
