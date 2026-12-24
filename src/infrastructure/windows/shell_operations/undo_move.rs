//! Identifies moved items and moves them back without replacing anything.

use super::organizer_move::rename_file_handle;
use crate::domain::undo::FileIdentity;
use std::path::Path;

const FILE_READ_ATTRIBUTES: u32 = 0x0080;
const DELETE: u32 = 0x0001_0000;
/// Opens folders too, and a link itself instead of its target.
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;

const ERROR_FILE_NOT_FOUND: i32 = 2;
const ERROR_PATH_NOT_FOUND: i32 = 3;
const ERROR_NOT_SAME_DEVICE: i32 = 17;

#[derive(Debug, PartialEq, Eq)]
pub enum MoveBackError {
    /// The item is no longer where the move put it, or it is another item now.
    Gone,
    /// The original folder is on another volume.
    OtherDrive,
    /// The original path is taken, its folder is gone, or the item is in use.
    Blocked,
}

fn open_item(path: &Path, access: u32) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;

    std::fs::OpenOptions::new()
        .access_mode(access)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// The 128-bit file ID where the file system has one: the 64-bit index is not
/// unique on ReFS. FAT and exFAT have no 128-bit ID and report zero, and some
/// network file systems refuse the query; those use the 64-bit index.
pub(crate) fn identity_of(file: &std::fs::File) -> std::io::Result<FileIdentity> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FileIdInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO,
    };

    let handle = HANDLE(file.as_raw_handle());
    let mut id = FILE_ID_INFO::default();
    let read = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            std::ptr::addr_of_mut!(id).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    let file_index = u128::from_le_bytes(id.FileId.Identifier);
    // All ones means the file system could not give this file a unique ID.
    if read.is_ok() && file_index != 0 && file_index != u128::MAX {
        return Ok(FileIdentity {
            volume_serial: id.VolumeSerialNumber,
            file_index,
        });
    }

    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(handle, &mut info)
            .map_err(|_| std::io::Error::last_os_error())?;
    }
    Ok(FileIdentity {
        volume_serial: info.dwVolumeSerialNumber.into(),
        file_index: ((info.nFileIndexHigh as u128) << 32) | info.nFileIndexLow as u128,
    })
}

/// The identity of the file or folder at `path`.
pub fn item_identity(path: &Path) -> std::io::Result<FileIdentity> {
    identity_of(&open_item(path, FILE_READ_ATTRIBUTES)?)
}

/// Renames the item at `current` back to `original` on the same volume. The
/// identity is checked on the handle that performs the rename, so no other
/// item can be moved, and an existing `original` is never replaced.
pub fn move_back(
    current: &Path,
    original: &Path,
    expected: FileIdentity,
) -> Result<(), MoveBackError> {
    let file = match open_item(current, FILE_READ_ATTRIBUTES | DELETE) {
        Ok(file) => file,
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND)
            ) =>
        {
            return Err(MoveBackError::Gone)
        }
        Err(_) => return Err(MoveBackError::Blocked),
    };
    if identity_of(&file).ok() != Some(expected) {
        return Err(MoveBackError::Gone);
    }
    rename_file_handle(&file, original).map_err(|error| match error.raw_os_error() {
        Some(ERROR_NOT_SAME_DEVICE) => MoveBackError::OtherDrive,
        _ => MoveBackError::Blocked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_folder_goes_back_with_its_contents() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("folder");
        let moved = root.path().join("target").join("folder");
        std::fs::create_dir_all(moved.join("inner")).unwrap();
        std::fs::write(moved.join("inner").join("file.txt"), b"1").unwrap();
        let identity = item_identity(&moved).unwrap();

        assert_eq!(move_back(&moved, &original, identity), Ok(()));

        assert_eq!(
            std::fs::read(original.join("inner").join("file.txt")).unwrap(),
            b"1"
        );
        assert!(!moved.exists());
    }

    #[test]
    fn an_item_at_the_original_path_is_never_replaced() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("file.txt");
        let moved = root.path().join("moved.txt");
        std::fs::write(&original, b"newcomer").unwrap();
        std::fs::write(&moved, b"moved").unwrap();
        let identity = item_identity(&moved).unwrap();

        assert_eq!(
            move_back(&moved, &original, identity),
            Err(MoveBackError::Blocked)
        );

        assert_eq!(std::fs::read(&original).unwrap(), b"newcomer");
        assert_eq!(std::fs::read(&moved).unwrap(), b"moved");
    }

    #[test]
    fn items_in_one_folder_have_their_own_identity_which_a_rename_keeps() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first.txt");
        let second = root.path().join("second.txt");
        let renamed = root.path().join("renamed.txt");
        std::fs::write(&first, b"1").unwrap();
        std::fs::write(&second, b"2").unwrap();
        let identity = item_identity(&first).unwrap();

        assert_ne!(identity, item_identity(&second).unwrap());
        assert_ne!(identity, item_identity(root.path()).unwrap());
        std::fs::rename(&first, &renamed).unwrap();
        assert_eq!(identity, item_identity(&renamed).unwrap());
    }

    #[test]
    fn another_item_that_took_the_moved_path_stays_put() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("file.txt");
        let moved = root.path().join("moved.txt");
        std::fs::write(&moved, b"moved").unwrap();
        let identity = item_identity(&moved).unwrap();
        std::fs::remove_file(&moved).unwrap();
        std::fs::write(&moved, b"another").unwrap();

        assert_eq!(
            move_back(&moved, &original, identity),
            Err(MoveBackError::Gone)
        );

        assert!(!original.exists());
        assert_eq!(std::fs::read(&moved).unwrap(), b"another");
    }

    #[test]
    fn a_missing_item_is_reported_as_gone() {
        let root = tempfile::tempdir().unwrap();
        let identity = FileIdentity {
            volume_serial: 0,
            file_index: 0,
        };
        assert_eq!(
            move_back(
                &root.path().join("moved.txt"),
                &root.path().join("file.txt"),
                identity
            ),
            Err(MoveBackError::Gone)
        );
    }
}
