//! Coordinate diagnostic handles with cleanup validation and removal.

use super::{is_lock_error, OwnedHandle};
use crate::domain::undo::FileIdentity;
use parking_lot::{Condvar, Mutex, RwLock};
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    ReOpenFile, DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
};

// A successful probe could otherwise make a concurrent scan see a sharing
// violation. Normal opens stay parallel. Only the probe and close are exclusive.
static SHARING_CHECK: RwLock<()> = RwLock::new(());

pub(crate) fn open_for_cleanup(path: &Path) -> std::io::Result<File> {
    // Writers can share DELETE while still producing the file. Keep excluding
    // writers and renames for the lifetime of the verified cleanup handle.
    let _guard = SHARING_CHECK.read();
    File::options()
        .access_mode((DELETE | FILE_READ_ATTRIBUTES).0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
}

pub(super) fn still_locked(file: &File) -> bool {
    let _guard = SHARING_CHECK.write();
    // SAFETY: the original file remains open through this synchronous call.
    let probe = unsafe {
        ReOpenFile(
            HANDLE(file.as_raw_handle()),
            (DELETE | FILE_READ_ATTRIBUTES).0,
            FILE_SHARE_READ,
            FILE_FLAG_OPEN_REPARSE_POINT,
        )
    };
    match probe {
        Ok(handle) => {
            drop(OwnedHandle::new(handle));
            false
        }
        Err(error) => {
            let code = error.code().0 as u32;
            code >> 16 == 0x8007 && is_lock_error(code & 0xffff)
        }
    }
}

// Even with FILE_SHARE_DELETE, an open handle can defer the unlink and leave
// a parent directory nonempty. The single lookup worker publishes its file
// ID before opening it. Only a removal of that same file needs to wait.
static QUERY: Mutex<Option<FileIdentity>> = Mutex::new(None);
static CLOSED: Condvar = Condvar::new();

pub(super) struct Query;

impl Query {
    pub(super) fn begin(id: FileIdentity) -> Self {
        let mut active = QUERY.lock();
        while active.is_some() {
            CLOSED.wait(&mut active);
        }
        *active = Some(id);
        Self
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        *QUERY.lock() = None;
        CLOSED.notify_all();
    }
}

/// Hold through marking and closing the verified handle so a lookup cannot
/// start between those two steps.
pub(crate) fn before_unlink(id: FileIdentity) -> impl Drop {
    let mut active = QUERY.lock();
    while *active == Some(id) {
        CLOSED.wait(&mut active);
    }
    active
}
