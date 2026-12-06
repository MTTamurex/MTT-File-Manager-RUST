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
fn remove_index_files<'a>(data: impl Iterator<Item = &'a Path>) -> (usize, HashSet<PathBuf>) {
    let mut removed = 0;
    let mut bins = HashSet::new();
    for data in data {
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
        let (removed, bins) = remove_index_files(data.into_iter());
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
        let (removed, _) = remove_index_files(std::iter::once(data.as_path()));
        assert_eq!(removed, 0);
        assert!(index.is_dir());
    }
}
