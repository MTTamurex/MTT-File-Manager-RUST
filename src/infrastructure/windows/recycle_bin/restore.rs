//! Puts a Recycle Bin entry back where it was deleted from.

use super::index_cleanup;
use crate::domain::undo::FileIdentity;
use crate::infrastructure::windows::shell_operations::{item_identity, move_back, MoveBackError};
use std::path::Path;

/// Renames `bin_entry` (a `$R…` entry, on the same volume as the folder it
/// came from) back to `original`, then removes its index record. Unlike
/// Shell's restore, this never replaces an item that took `original`, and it
/// leaves no orphan index record behind. `expected` is the identity the entry
/// had when it was recycled; without it, the entry now at `bin_entry` is used.
pub fn restore_from_recycle_bin(
    bin_entry: &Path,
    original: &Path,
    expected: Option<FileIdentity>,
) -> Result<(), MoveBackError> {
    let identity = match expected {
        Some(identity) => identity,
        None => item_identity(bin_entry).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => MoveBackError::Gone,
            _ => MoveBackError::Blocked,
        })?,
    };
    move_back(bin_entry, original, identity)?;
    index_cleanup::settle(std::iter::once(bin_entry));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // A plain folder stands in for the bin: the restore is the same rename.
    #[test]
    fn restore_removes_the_index_record_and_never_replaces() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("$RABC123.txt");
        let index = root.path().join("$IABC123.txt");
        let original = root.path().join("file.txt");
        std::fs::write(&data, b"recycled").unwrap();
        std::fs::write(&index, b"index").unwrap();
        std::fs::write(&original, b"newcomer").unwrap();

        assert!(matches!(
            restore_from_recycle_bin(&data, &original, None),
            Err(MoveBackError::Blocked)
        ));
        assert_eq!(std::fs::read(&original).unwrap(), b"newcomer");
        assert!(data.exists() && index.exists());

        std::fs::remove_file(&original).unwrap();
        restore_from_recycle_bin(&data, &original, None).unwrap();
        assert_eq!(std::fs::read(&original).unwrap(), b"recycled");
        assert!(!data.exists() && !index.exists());
    }

    #[test]
    fn a_missing_entry_is_gone() {
        let root = tempfile::tempdir().unwrap();
        assert!(matches!(
            restore_from_recycle_bin(
                &root.path().join("$RABC123.txt"),
                &root.path().join("file.txt"),
                None
            ),
            Err(MoveBackError::Gone)
        ));
    }
}
