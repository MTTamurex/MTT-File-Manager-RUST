//! Capture the resolved directory shown in the permission prompt. The helper
//! must find the same name and identity on its actual WRITE_DAC handle.
use crate::domain::undo::FileIdentity;
use crate::infrastructure::windows::shell_operations::{
    final_path_from_file, item_identity_from_handle,
};
use std::fs::File;
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GrantTarget {
    pub(super) resolved: PathBuf,
    pub(super) identity: FileIdentity,
}

fn code(error: io::Error) -> u32 {
    error.raw_os_error().unwrap_or(5) as u32
}

impl GrantTarget {
    pub(crate) fn identify(path: &Path) -> Result<Self, u32> {
        if !path.is_absolute() {
            return Err(87);
        }
        // Query metadata even when the user cannot list the directory. This
        // handle supplies a snapshot only; no rename protection is assumed.
        let file = File::options()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(path)
            .map_err(code)?;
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
