//! NTFS updates ChangeTime on the remaining hard links when one name is
//! removed. Accept only the exact state observed across our own unlink.

use super::{inspect_open, item_identity_from_handle, same_attributes, CheckedEntry};
use std::collections::HashMap;
use std::fs::File;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    ExtendedFileIdType, OpenFileById, FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_128,
    FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
    FILE_SHARE_DELETE, FILE_SHARE_READ,
};

#[derive(Default)]
pub(crate) struct LinkChanges {
    /// Most recently observed stamp -> stamp at review, for this run only.
    reviewed: HashMap<u64, u64>,
}

impl LinkChanges {
    pub(super) fn reviewed_stamp(&self, current: u64) -> u64 {
        self.reviewed.get(&current).copied().unwrap_or(current)
    }

    /// A second handle on the same *name* would defer the unlink until it
    /// closed. Open by file ID so we can keep writers out and read the new
    /// metadata across the close. No file contents are read.
    pub(crate) fn observe(entry: &CheckedEntry) -> Option<File> {
        if entry.link_count <= 1 || entry.children.is_some() {
            return None;
        }
        let id = item_identity_from_handle(&entry.handle).ok()?;
        let descriptor = FILE_ID_DESCRIPTOR {
            dwSize: std::mem::size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: ExtendedFileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 {
                ExtendedFileId: FILE_ID_128 {
                    Identifier: id.file_index.to_le_bytes(),
                },
            },
        };
        // SAFETY: the volume hint stays open, the descriptor matches its tag,
        // and the newly owned handle is transferred to File exactly once.
        let observer = unsafe {
            let handle = OpenFileById(
                HANDLE(entry.handle.as_raw_handle()),
                &descriptor,
                (FILE_READ_ATTRIBUTES | FILE_READ_DATA).0,
                FILE_SHARE_READ | FILE_SHARE_DELETE,
                None,
                FILE_FLAG_OPEN_REPARSE_POINT,
            )
            .ok()?;
            File::from_raw_handle(handle.0)
        };
        (item_identity_from_handle(&observer).ok()? == id).then_some(observer)
    }

    pub(crate) fn record(&mut self, removed: CheckedEntry, observer: File) {
        drop(removed.handle);
        let Ok(after) = inspect_open(observer, false) else {
            return;
        };
        if after.link_count == removed.link_count - 1
            && after.size == removed.size
            && same_attributes(&after.basic, &removed.basic)
        {
            let original = self
                .reviewed
                .remove(&removed.stamp)
                .unwrap_or(removed.stamp);
            self.reviewed.insert(after.stamp, original);
        }
    }
}
