//! A shared reader can keep a bin data file listed after deletion is requested.
//! On volumes supporting POSIX unlink, closing our handle removes the name;
//! existing readers retain access to the data until they close their handles.
use crate::infrastructure::windows::shell_operations::delete_checked_entry;
use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use windows::Win32::Foundation::{
    ERROR_CALL_NOT_IMPLEMENTED, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER,
    ERROR_NOT_SUPPORTED, HANDLE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    FileDispositionInfoEx, GetVolumeInformationByHandleW, SetFileInformationByHandle,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_FORCE_IMAGE_SECTION_CHECK,
    FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    FILE_DISPOSITION_INFO_EX, FILE_DISPOSITION_INFO_EX_FLAGS,
};
use windows::Win32::System::SystemServices::FILE_SUPPORTS_POSIX_UNLINK_RENAME;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileRemoval {
    OnClose,
    Posix,
}

impl FileRemoval {
    /// Query once per pinned bin. Its walk never crosses reparse points.
    pub(super) fn for_volume(directory: &File) -> Self {
        let mut flags = 0;
        // SAFETY: the directory remains open and only the flags output is requested.
        let result = unsafe {
            GetVolumeInformationByHandleW(
                HANDLE(directory.as_raw_handle()),
                None,
                None,
                None,
                Some(&mut flags),
                None,
            )
        };
        if result.is_ok() && flags & FILE_SUPPORTS_POSIX_UNLINK_RENAME != 0 {
            Self::Posix
        } else {
            Self::OnClose
        }
    }

    pub(super) fn remove(self, file: &File, attributes: u32) -> io::Result<()> {
        let read_only = attributes & FILE_ATTRIBUTE_READONLY.0 != 0;
        let regular = attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT).0 == 0;
        if self == Self::OnClose || !regular {
            return delete_checked_entry(file, read_only);
        }
        unlink(file, read_only).or_else(|error| handle_unlink_error(file, read_only, error))
    }
}

// A driver may reject the extended flags even on a capable volume.
// Only an unsupported request can fall back on the same checked handle.
fn handle_unlink_error(
    file: &File,
    read_only: bool,
    error: windows::core::Error,
) -> io::Result<()> {
    match WIN32_ERROR::from_error(&error) {
        Some(
            ERROR_INVALID_FUNCTION
            | ERROR_NOT_SUPPORTED
            | ERROR_INVALID_PARAMETER
            | ERROR_CALL_NOT_IMPLEMENTED,
        ) => delete_checked_entry(file, read_only),
        Some(code) => Err(io::Error::from_raw_os_error(code.0 as i32)),
        None => Err(error.into()),
    }
}

fn unlink(file: &File, read_only: bool) -> windows::core::Result<()> {
    let mut flags = FILE_DISPOSITION_FLAG_DELETE.0
        | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
        | FILE_DISPOSITION_FLAG_FORCE_IMAGE_SECTION_CHECK.0;
    if read_only {
        flags |= FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0;
    }
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_INFO_EX_FLAGS(flags),
    };
    // SAFETY: the verified handle and the matching disposition buffer live through the call.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfoEx,
            std::ptr::addr_of!(info).cast(),
            size_of_val(&info) as u32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    use windows::Win32::Storage::FileSystem::DELETE;

    #[test]
    fn only_unsupported_requests_retry_on_the_checked_handle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.tmp");
        std::fs::write(&path, b"data").unwrap();
        // Simulate driver errors with a handle that could actually delete the file.
        let file = File::options().access_mode(DELETE.0).open(&path).unwrap();
        for code in [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION] {
            let error = handle_unlink_error(&file, false, code.to_hresult().into()).unwrap_err();
            assert_eq!(error.raw_os_error(), Some(code.0 as i32));
        }
        handle_unlink_error(&file, false, ERROR_NOT_SUPPORTED.to_hresult().into()).unwrap();
        drop(file);
        assert!(!path.try_exists().unwrap());
    }
}
