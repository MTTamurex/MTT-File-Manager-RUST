//! Check identity on the same handle that granted directory listing access.

use std::fs::File;
use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FileAttributeTagInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_GENERIC_READ, FILE_LIST_DIRECTORY,
    FILE_NAME_OPENED, GETFINALPATHNAMEBYHANDLE_FLAGS, VOLUME_NAME_GUID,
};

use crate::file_index::{VolumeIndex, FRN_MASK};

pub(crate) struct DirectoryIdentity {
    /// Keep the sequence number when comparing two live references.
    pub file_id: u64,
    pub serial: u32,
}

impl DirectoryIdentity {
    pub(crate) fn read(file: &File) -> Option<Self> {
        let (identity, link) = Self::inspect(file)?;
        (!link).then_some(identity)
    }

    /// A name surrogate (junction or symlink) can only be used to report
    /// the link itself. Cloud directories have their own indexed children.
    pub(crate) fn inspect(file: &File) -> Option<(Self, bool)> {
        let handle = HANDLE(file.as_raw_handle());
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file owns the handle throughout this synchronous call.
        unsafe { GetFileInformationByHandle(handle, &mut info) }.ok()?;
        if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0 {
            return None;
        }
        let link = if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
            // SAFETY: same handle and correctly sized attribute/tag pair.
            unsafe {
                GetFileInformationByHandleEx(
                    handle,
                    FileAttributeTagInfo,
                    (&raw mut tag).cast(),
                    size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
                )
            }
            .ok()?;
            is_link_tag(tag.ReparseTag)?
        } else {
            false
        };
        Some((
            Self {
                file_id: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
                serial: info.dwVolumeSerialNumber,
            },
            link,
        ))
    }

    pub(crate) fn matches(&self, frn: u64, serial: u32) -> bool {
        self.serial == serial && self.file_id & FRN_MASK == frn
    }
}

fn is_link_tag(tag: u32) -> Option<bool> {
    if crate::mft_reader::is_cloud_reparse_tag(tag) {
        Some(false)
    } else {
        // IsReparseTagNameSurrogate. Unknown filters are inconclusive.
        (tag & 0x2000_0000 != 0).then_some(true)
    }
}

/// Snapshot once per volume before doing I/O outside the index lock. Directory
/// numbers from the filesystem walker are synthetic, unlike MFT references.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IndexedVolume {
    pub(super) drive: char,
    serial: u32,
    root: String,
    pub(super) journal_id: u64,
    pub(super) generation: u64,
}

impl IndexedVolume {
    pub(crate) fn of(vol: &VolumeIndex) -> Self {
        Self {
            drive: vol.drive_letter,
            serial: vol.volume_serial,
            root: vol.volume_id.clone(),
            journal_id: vol.journal_id,
            generation: vol.scope_log_id(),
        }
    }

    pub(crate) fn matches(&self, vol: &VolumeIndex) -> bool {
        self.generation == vol.scope_log_id()
            && self.drive == vol.drive_letter
            && self.journal_id == vol.journal_id
            && self.serial == vol.volume_serial
            && self.root == vol.volume_id
    }

    /// Opening a volume device requires the GUID path without the final slash.
    pub(super) fn device_path(&self) -> Option<&str> {
        let guid = self
            .root
            .strip_prefix(r"\\?\Volume{")?
            .strip_suffix("}\\")?;
        (guid.len() == 36
            && guid.bytes().enumerate().all(|(i, ch)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    ch == b'-'
                } else {
                    ch.is_ascii_hexdigit()
                }
            }))
        .then(|| &self.root[..self.root.len() - 1])
    }

    #[cfg(test)]
    pub(crate) fn test_root(path: &str) -> String {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;

        let mount: Vec<_> = path[..3].encode_utf16().chain([0]).collect();
        let mut guid = [0u16; 128];
        unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(mount.as_ptr()), &mut guid) }.unwrap();
        String::from_utf16_lossy(&guid)
            .trim_end_matches('\0')
            .to_owned()
    }

    /// Use the volume GUID from discovery, independent of drive-letter
    /// mappings in the client's session. Check the opened name even when
    /// a real file ID is known; a redirected path can lead to that same ID.
    pub(crate) fn open_path(&self, path: &str, access: u32) -> std::io::Result<File> {
        use std::io::{Error, ErrorKind};
        let mismatch = || Error::new(ErrorKind::InvalidData, "Indexed directory identity changed");
        let bytes = path.as_bytes();
        // Discovery skips volumes without a GUID. Never fall back to a
        // client-specific drive mapping for a missing or invalid identity.
        let device = self.device_path().ok_or_else(mismatch)?;
        if !self.drive.is_ascii_alphabetic()
            || !bytes
                .first()
                .is_some_and(|drive| drive.eq_ignore_ascii_case(&(self.drive as u8)))
            || !matches!(bytes.get(1..3), Some(b":\\" | b":/"))
        {
            return Err(mismatch());
        }
        let relative = path[3..].trim_end_matches(['\\', '/']);
        if relative.contains([':', '\0'])
            || (!relative.is_empty()
                && relative
                    .split(['\\', '/'])
                    .any(|part| matches!(part, "" | "." | "..")))
        {
            return Err(mismatch());
        }
        let normalized;
        let relative = if relative.contains('/') {
            normalized = relative.replace('/', "\\");
            normalized.as_str()
        } else {
            relative
        };
        let file = super::native_open::on_volume(device, relative, access)?;
        if !matches_opened_path(&file, &self.root, relative) {
            return Err(mismatch());
        }
        Ok(file)
    }

    fn checked_directory(
        &self,
        path: &str,
        frn: Option<u64>,
        access: u32,
    ) -> std::io::Result<(File, bool)> {
        let file = self.open_path(path, access)?;
        let (actual, link) =
            DirectoryIdentity::inspect(&file).ok_or(std::io::ErrorKind::InvalidData)?;
        if actual.serial != self.serial || frn.is_some_and(|frn| actual.file_id & FRN_MASK != frn) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok((file, link))
    }

    pub(super) fn open(&self, path: &str, frn: Option<u64>, access: u32) -> std::io::Result<File> {
        let (file, link) = self.checked_directory(path, frn, access)?;
        if link {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(file)
    }

    /// A zero summary for a junction needs list rights on the link itself.
    /// This handle is never used to authorize indexed contents or its target.
    pub(super) fn open_empty(&self, path: &str, frn: u64) -> std::io::Result<File> {
        self.checked_directory(path, Some(frn), FILE_LIST_DIRECTORY.0)
            .map(|(file, _)| file)
    }

    /// A transient failure is hidden, but must not enter a shared decision cache.
    fn allowed(&self, path: &str, frn: u64, access: u32) -> Option<bool> {
        match self.checked_directory(path, (self.journal_id != 0).then_some(frn), access) {
            // A known link has no indexed contents to grant. Retrying every
            // junction on a timer would repeatedly invalidate a warm scope.
            Ok((_, link)) => Some(!link),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Some(false),
            Err(_) => None,
        }
    }

    pub(super) fn can_list(&self, path: &str, frn: u64) -> Option<bool> {
        self.allowed(path, frn, FILE_LIST_DIRECTORY.0)
    }

    pub(crate) fn can_read(&self, path: &str, frn: u64) -> Option<bool> {
        self.allowed(path, frn, FILE_GENERIC_READ.0)
    }
}

fn matches_opened_path(file: &File, root: &str, relative: &str) -> bool {
    let mut short = [0u16; 512];
    let query = |buf: &mut [u16]| unsafe {
        GetFinalPathNameByHandleW(
            HANDLE(file.as_raw_handle()),
            buf,
            GETFINALPATHNAMEBYHANDLE_FLAGS(VOLUME_NAME_GUID.0 | FILE_NAME_OPENED.0),
        )
    } as usize;
    let len = query(&mut short);
    let mut long;
    let path = if len < short.len() {
        &short[..len]
    } else {
        if len > 32_768 {
            return false;
        }
        long = vec![0; len];
        let written = query(&mut long);
        if written >= long.len() {
            return false;
        }
        &long[..written]
    };
    let Some((prefix, opened)) = path.split_at_checked(root.len()) else {
        return false;
    };
    // A filesystem walk uses synthetic numbers. In that case the path on
    // the verified volume is the identity; a redirected ancestor can move
    // the lookup to another directory even on that same volume.
    prefix
        .iter()
        .zip(root.bytes())
        .all(|(&unit, byte)| unit < 128 && (unit as u8).eq_ignore_ascii_case(&byte))
        && opened.iter().copied().eq(relative.encode_utf16())
}

#[cfg(test)]
mod tests;
