//! Capture the resolved directory shown in the permission prompt. The helper
//! must find the same name and identity on its actual WRITE_DAC handle.
use crate::domain::undo::FileIdentity;
use crate::infrastructure::windows::shell_operations::{
    final_path_from_file, item_identity_from_handle,
};
use std::fs::File;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use windows::core::HSTRING;
use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    NtOpenFile, RtlDosPathNameToNtPathName_U_WithStatus, FILE_DIRECTORY_FILE,
};
use windows::Win32::Foundation::{
    RtlNtStatusToDosError, ERROR_ACCESS_DENIED, HANDLE, OBJ_CASE_INSENSITIVE, STATUS_SUCCESS,
    UNICODE_STRING,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE,
};
use windows::Win32::System::WindowsProgramming::RtlFreeUnicodeString;
use windows::Win32::System::IO::IO_STATUS_BLOCK;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GrantTarget {
    pub(super) resolved: PathBuf,
    pub(super) identity: FileIdentity,
}

fn code(error: io::Error) -> u32 {
    error.raw_os_error().unwrap_or(5) as u32
}

/// CreateFileW requests SYNCHRONIZE even with zero desired access. A protected
/// directory can still allow FILE_READ_ATTRIBUTES alone. Follow junctions as
/// usual so the handle identifies the same destination the helper will open.
fn open_attributes_only(path: &Path) -> Result<File, u32> {
    let path = HSTRING::from(path);
    if path.contains(&0) {
        return Err(87);
    }
    let mut name = UNICODE_STRING::default();
    let mut handle = HANDLE::default();
    // SAFETY: the input is NUL-terminated. The converted name stays alive
    // through NtOpenFile and is freed on both success and failure.
    unsafe {
        let status = RtlDosPathNameToNtPathName_U_WithStatus(&path, &mut name, None, None);
        if status != STATUS_SUCCESS {
            return Err(RtlNtStatusToDosError(status));
        }
        let attributes = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            ObjectName: &name,
            Attributes: OBJ_CASE_INSENSITIVE,
            ..Default::default()
        };
        let status = NtOpenFile(
            &mut handle,
            FILE_READ_ATTRIBUTES.0,
            &attributes,
            &mut IO_STATUS_BLOCK::default(),
            (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0,
            FILE_DIRECTORY_FILE.0,
        );
        RtlFreeUnicodeString(&mut name);
        if status != STATUS_SUCCESS {
            return Err(RtlNtStatusToDosError(status));
        }
        // Only metadata queries use this handle; no synchronous reads or writes.
        Ok(File::from_raw_handle(handle.0))
    }
}

impl GrantTarget {
    pub(crate) fn identify(path: &Path) -> Result<Self, u32> {
        if !path.is_absolute() {
            return Err(87);
        }
        // Query metadata even when the user cannot list the directory. This
        // handle supplies a snapshot only; no rename protection is assumed.
        let file = match File::options()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)
        {
            Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32) => {
                open_attributes_only(path)?
            }
            result => result.map_err(code)?,
        };
        Self::from_file(&file)
    }

    pub(super) fn from_file(file: &File) -> Result<Self, u32> {
        if !file.metadata().map_err(code)?.is_dir() {
            return Err(267);
        }
        let identity = item_identity_from_handle(file).map_err(code)?;
        let resolved = final_path_from_file(file).map_err(code)?;
        if matches!(identity.file_index, 0 | u128::MAX)
            || identity.file_index == u128::from(u64::MAX)
            || !resolved.is_absolute()
            || resolved.to_str().is_none()
        {
            return Err(5);
        }
        Ok(Self { resolved, identity })
    }

    pub(crate) fn display_path(&self) -> String {
        let name = self.resolved.to_string_lossy();
        if let Some(unc) = name.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else if let Some(drive) = name
            .strip_prefix(r"\\?\")
            .filter(|s| s.as_bytes().get(1) == Some(&b':'))
        {
            drive.to_owned()
        } else {
            name.into_owned()
        }
    }
}
