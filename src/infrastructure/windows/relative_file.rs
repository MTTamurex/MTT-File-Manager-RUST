//! Single-component operations relative to an open parent. Descendants can
//! never redirect an archive write or a Recycle Bin operation.
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;

use windows::core::PWSTR;
use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    FileRenameInformation, NtCreateFile, NtSetInformationFile, FILE_CREATE, FILE_DIRECTORY_FILE,
    FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_IF, FILE_OPEN_REPARSE_POINT,
    FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_OPTIONS,
};
use windows::Win32::Foundation::{
    RtlNtStatusToDosError, ERROR_ACCESS_DENIED, HANDLE, NTSTATUS, OBJ_CASE_INSENSITIVE,
    OBJ_DONT_REPARSE, STATUS_DELETE_PENDING, STATUS_FILE_IS_A_DIRECTORY, STATUS_NOT_A_DIRECTORY,
    STATUS_SUCCESS, UNICODE_STRING,
};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_LIST_DIRECTORY,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_TRAVERSE, SYNCHRONIZE,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;

fn check(status: NTSTATUS) -> Result<(), NTSTATUS> {
    if status == STATUS_SUCCESS {
        Ok(())
    } else {
        Err(status)
    }
}

fn io_error(status: NTSTATUS) -> io::Error {
    io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
}

fn component(name: &OsStr) -> io::Result<Vec<u16>> {
    let wide: Vec<_> = name.encode_wide().take(256).collect();
    if wide.is_empty()
        || wide.len() > 255
        || name == "."
        || name == ".."
        || wide.iter().any(|u| matches!(*u, 0 | 47 | 58 | 92))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid relative name",
        ));
    }
    Ok(wide)
}

pub(crate) struct Directory(File);

enum Operation {
    CreateDirectory { exclusive: bool },
    OpenDirectory(FILE_ACCESS_RIGHTS),
    CreateFile,
    InspectEntry,
    ReadZone,
    CreateZone,
    OpenForRemoval(NTCREATEFILE_CREATE_OPTIONS),
}

/// FILE_LIST_DIRECTORY would request FILE_READ_DATA on a regular file.
/// Ask for listing only if the name designates a directory. Never retry
/// a pending deletion or a name that changed type between the two opens.
pub(super) fn open_removal_root(parent: &File, name: &OsStr) -> io::Result<Option<File>> {
    let mut wide = component(name)?;
    let mut open =
        |kind| Directory::open_relative(parent, &mut wide, Operation::OpenForRemoval(kind));
    let result = match open(FILE_NON_DIRECTORY_FILE) {
        Err(STATUS_FILE_IS_A_DIRECTORY) => open(FILE_DIRECTORY_FILE),
        result => result,
    };
    match result {
        Err(STATUS_DELETE_PENDING | STATUS_NOT_A_DIRECTORY) => Ok(None),
        result => result.map(Some).map_err(io_error),
    }
}

/// A listed directory must still be a directory. A leaf can be a junction.
pub(super) fn open_for_removal(parent: &File, name: &OsStr, list: bool) -> io::Result<File> {
    let kind = if list {
        FILE_DIRECTORY_FILE
    } else {
        Default::default()
    };
    Directory::open_component(parent, name, Operation::OpenForRemoval(kind))
}

/// Metadata only, with full sharing, including deletion. Never follow a link.
pub(super) fn inspect_entry(parent: &File, name: &OsStr) -> io::Result<File> {
    Directory::open_component(parent, name, Operation::InspectEntry)
}

/// Win32 maps both pending deletion and ordinary access denial to error 5.
/// Only the native status of the entry itself confirms a pending deletion.
pub(super) fn is_delete_pending(path: &Path) -> bool {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let (Ok(dir), Ok(mut name)) = (Directory::open_root(parent), component(name)) else {
        return false;
    };
    matches!(
        Directory::open_relative(dir.file(), &mut name, Operation::InspectEntry),
        Err(STATUS_DELETE_PENDING)
    )
}

/// Always resolve the stream on the open file, including after a name collision.
fn zone_stream(file: &File, operation: Operation) -> io::Result<File> {
    let mut name = b":Zone.Identifier:$DATA".map(u16::from);
    Directory::open_relative(file, &mut name, operation).map_err(io_error)
}

pub(crate) fn open_zone(file: &File) -> io::Result<File> {
    zone_stream(file, Operation::ReadZone)
}

impl Directory {
    pub(crate) fn file(&self) -> &File {
        &self.0
    }

    pub(crate) fn open_root(path: &Path) -> io::Result<Self> {
        // Both rights participate in delete sharing checks. Opening with
        // FILE_LIST_DIRECTORY was faster on NTFS. A writable destination
        // may allow traversal while explicitly denying listing.
        let open = |access: FILE_ACCESS_RIGHTS| {
            File::options()
                .access_mode((access | FILE_READ_ATTRIBUTES | SYNCHRONIZE).0)
                .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
                .open(path)
        };
        let file = match open(FILE_LIST_DIRECTORY) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => open(FILE_TRAVERSE)?,
            result => result?,
        };
        if !file.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        Ok(Self(file))
    }

    pub(crate) fn child(&self, name: &OsStr) -> io::Result<Self> {
        Self::plain(Self::open_component(
            &self.0,
            name,
            Operation::CreateDirectory { exclusive: false },
        )?)
    }

    /// Create a new directory and keep it pinned for the operation that fills
    /// it. An existing name, including a junction, is always a conflict.
    pub(crate) fn create_new_child(&self, name: &OsStr) -> io::Result<Self> {
        Self::open_component(
            &self.0,
            name,
            Operation::CreateDirectory { exclusive: true },
        )
        .map(Self)
    }

    /// Never create missing system directories or resolve links in their place.
    pub(crate) fn existing_child(
        &self,
        name: &OsStr,
        access: FILE_ACCESS_RIGHTS,
    ) -> io::Result<Self> {
        Self::plain(Self::open_component(
            &self.0,
            name,
            Operation::OpenDirectory(access),
        )?)
    }

    fn plain(child: File) -> io::Result<Self> {
        let meta = child.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Unsafe relative directory",
            ));
        }
        Ok(Self(child))
    }

    pub(crate) fn create(&self, name: &OsStr) -> io::Result<PendingFile> {
        let file = Self::open_component(&self.0, name, Operation::CreateFile)?;
        Ok(PendingFile {
            file,
            complete: false,
        })
    }

    fn open_component(parent: &File, name: &OsStr, operation: Operation) -> io::Result<File> {
        let mut wide = component(name)?;
        Self::open_relative(parent, &mut wide, operation).map_err(io_error)
    }

    fn open_relative(
        parent: &File,
        wide: &mut [u16],
        operation: Operation,
    ) -> Result<File, NTSTATUS> {
        let bytes = size_of_val(wide) as u16;
        let name = UNICODE_STRING {
            Length: bytes,
            MaximumLength: bytes,
            Buffer: PWSTR(wide.as_mut_ptr()),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: HANDLE(parent.as_raw_handle()),
            ObjectName: &name,
            Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
            ..Default::default()
        };
        // FILE_TRAVERSE counts as read access for Windows sharing checks.
        // Omitting FILE_SHARE_DELETE pins every directory until its handle closes.
        let (access, sharing, disposition, kind) = match operation {
            Operation::CreateDirectory { exclusive } => (
                FILE_TRAVERSE | FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                if exclusive { FILE_CREATE } else { FILE_OPEN_IF },
                FILE_DIRECTORY_FILE,
            ),
            Operation::OpenDirectory(access) => (
                access | FILE_TRAVERSE | FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE,
            ),
            Operation::CreateFile => (
                FILE_GENERIC_WRITE | DELETE,
                FILE_SHARE_MODE(0),
                FILE_CREATE,
                FILE_NON_DIRECTORY_FILE,
            ),
            Operation::InspectEntry => (
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_OPEN,
                Default::default(),
            ),
            Operation::ReadZone => (
                FILE_GENERIC_READ,
                FILE_SHARE_READ,
                FILE_OPEN,
                FILE_NON_DIRECTORY_FILE,
            ),
            // Delete sharing applies across streams: the exclusive main
            // handle already holds DELETE so it can discard a partial file.
            Operation::CreateZone => (
                FILE_GENERIC_WRITE,
                FILE_SHARE_DELETE,
                FILE_CREATE,
                FILE_NON_DIRECTORY_FILE,
            ),
            Operation::OpenForRemoval(kind) => {
                let mut rights = DELETE | FILE_READ_ATTRIBUTES;
                if kind == FILE_DIRECTORY_FILE {
                    rights |= FILE_LIST_DIRECTORY;
                }
                (rights, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN, kind)
            }
        };
        let mut handle = HANDLE::default();
        let mut io = IO_STATUS_BLOCK::default();
        // SAFETY: the counted name, parent handle and output buffers remain
        // live for the synchronous call. Only one path component is accepted.
        check(unsafe {
            NtCreateFile(
                &mut handle,
                access | SYNCHRONIZE,
                &attributes,
                &mut io,
                None,
                FILE_ATTRIBUTE_NORMAL,
                sharing,
                disposition,
                kind | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                None,
                0,
            )
        })?;
        // SAFETY: a successful NtCreateFile transferred ownership of this handle.
        Ok(unsafe { File::from_raw_handle(handle.0) })
    }

    /// SMB can report access denied while the winner of a no-replace rename
    /// still holds its exclusive handle. Only retry under another name if an
    /// attributes-only open in the same directory confirms the collision.
    pub(crate) fn rename_collision(&self, name: &OsStr, error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::AlreadyExists
            || (error.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32)
                && Self::open_component(&self.0, name, Operation::InspectEntry).is_ok())
    }

    /// Publish an open file under this exact directory, without replacement.
    pub(crate) fn rename(&self, file: &File, name: &OsStr) -> io::Result<()> {
        let name = component(name)?;
        let bytes = size_of_val(name.as_slice());
        let size =
            std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName) + bytes + size_of::<u16>();
        let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
        let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
        let mut io = IO_STATUS_BLOCK::default();
        // SAFETY: aligned, zeroed storage includes the complete UTF-16 name
        // and trailing NUL. Both handles remain open until the rename returns.
        unsafe {
            (*info).Anonymous.ReplaceIfExists = false;
            (*info).RootDirectory = HANDLE(self.0.as_raw_handle());
            (*info).FileNameLength = bytes as u32;
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                std::ptr::addr_of_mut!((*info).FileName).cast(),
                name.len(),
            );
            check(NtSetInformationFile(
                HANDLE(file.as_raw_handle()),
                &mut io,
                info.cast(),
                size as u32,
                FileRenameInformation,
            ))
            .map_err(io_error)
        }
    }
}

/// On errors, cancellation and unwinding, discard only the file we created.
pub(crate) struct PendingFile {
    file: File,
    complete: bool,
}

impl PendingFile {
    pub(crate) fn file(&self) -> &File {
        &self.file
    }

    pub(crate) fn create_zone(&self) -> io::Result<File> {
        zone_stream(&self.file, Operation::CreateZone)
    }

    pub(crate) fn complete(mut self) {
        self.complete = true;
    }
}

impl Drop for PendingFile {
    fn drop(&mut self) {
        if !self.complete
            && super::shell_operations::delete_checked_entry(&self.file, false).is_err()
        {
            log::warn!("Could not discard an unfinished file by handle");
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::junction as test_junction;
