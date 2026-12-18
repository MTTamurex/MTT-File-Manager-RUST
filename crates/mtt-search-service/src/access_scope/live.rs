//! Check identity on the same handle that granted directory listing access.

use std::collections::HashSet;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
};

use super::{walk, ClientToken};
use crate::file_index::FRN_MASK;
use crate::volume_indices::VolumeIndexHandle;

pub(crate) struct DirectoryIdentity {
    /// Keep the sequence number when comparing two live references.
    pub file_id: u64,
    pub serial: u32,
}

impl DirectoryIdentity {
    pub(crate) fn read(file: &File) -> Option<Self> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file owns the handle throughout this synchronous call.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
        if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0)
            != FILE_ATTRIBUTE_DIRECTORY.0
        {
            return None;
        }
        Some(Self {
            file_id: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            serial: info.dwVolumeSerialNumber,
        })
    }

    pub(crate) fn matches(&self, frn: u64, serial: u32) -> bool {
        self.serial == serial && self.file_id & FRN_MASK == frn
    }
}

/// Only used when a single lookup found a directory by ID at an unindexed
/// path. A permission check at its former location cannot cover this tree.
pub(super) fn exclusions(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    root_frn: u64,
    root_path: &str,
) -> HashSet<u64> {
    let (dirs, names, serial) = {
        let vol = handle.read();
        // A missing record must be repaired and retried before serving a
        // summary. The parent was already opened with the client's rights.
        if !vol
            .records
            .get(&root_frn)
            .is_some_and(|record| record.is_dir())
        {
            return HashSet::new();
        }
        let dirs = walk::collect_dirs(&vol, root_frn);
        if dirs.len() == 1 {
            return HashSet::new();
        }
        // Copy each component once. Construct full paths only for directories
        // we actually check, outside the index lock.
        let names: Vec<_> = dirs
            .iter()
            .map(|dir| {
                vol.records
                    .get(&dir.frn)
                    .and_then(|record| vol.names.try_get(record.name_ref()))
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        (dirs, names, vol.volume_serial)
    };
    walk::build_restricted(
        &dirs,
        |i| {
            if i == 0 {
                return true; // The caller already opened the root as the client.
            }
            let path = walk::path_from_names(&dirs, root_path, i, |j| &names[j]);
            File::options()
                .access_mode(FILE_LIST_DIRECTORY.0 | FILE_READ_ATTRIBUTES.0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(path)
                .ok()
                .and_then(|file| DirectoryIdentity::read(&file))
                .is_some_and(|id| id.matches(dirs[i].frn, serial))
        },
        |work| client.run_as(work).is_ok(),
    )
}
