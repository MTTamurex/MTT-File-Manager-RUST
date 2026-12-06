//! Per-volume facts needed before writing into the Recycle Bin directly.

use super::{index_record, policy};
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    FILE_ATTRIBUTE_REPARSE_POINT,
};
use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};

const DRIVE_FIXED: u32 = 3;
/// Existing index records read to confirm this volume uses the known format.
const FORMAT_PROBE_RECORDS: usize = 8;

pub(super) struct VolumeContext {
    pub(super) bin_dir: PathBuf,
    max_bytes: u64,
    /// Bin occupancy reported by Shell at load plus items recycled since.
    used_bytes: u64,
}

/// A volume's cached facts plus the space reserved by items being moved.
/// Reservations outlive reloads: parallel workers may still be committing
/// when Shell's work makes the cached facts stale.
pub(super) struct Volume {
    context: Option<VolumeContext>,
    stale: bool,
    in_flight: u64,
}

impl Volume {
    pub(super) fn new() -> Self {
        Self {
            context: None,
            stale: true,
            in_flight: 0,
        }
    }

    /// Reserves `size` and returns the bin directory, reloading stale facts
    /// first. Shell would purge older items to make room; this path never does.
    pub(super) fn reserve(
        &mut self,
        size: u64,
        load: impl FnOnce() -> Option<VolumeContext>,
    ) -> Option<PathBuf> {
        if self.stale {
            self.context = load();
            self.stale = false;
        }
        let context = self.context.as_ref()?;
        let total = context
            .used_bytes
            .checked_add(self.in_flight)?
            .checked_add(size)?;
        if total > context.max_bytes {
            return None;
        }
        self.in_flight += size;
        Some(context.bin_dir.clone())
    }

    /// Ends a reservation. A recycled item stays counted until the next
    /// reload; one that lands in the bin just before a reload is briefly
    /// counted twice, which only sends more items to Shell.
    pub(super) fn finish(&mut self, size: u64, recycled: bool) {
        self.in_flight = self.in_flight.saturating_sub(size);
        if let (true, Some(context)) = (recycled, self.context.as_mut()) {
            context.used_bytes = context.used_bytes.saturating_add(size);
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.stale = true;
    }
}

impl VolumeContext {
    pub(super) fn load(root: &str, user_sid: &str) -> Option<Self> {
        let root_wide = wide(Path::new(root));
        let root_ptr = PCWSTR(root_wide.as_ptr());
        if unsafe { GetDriveTypeW(root_ptr) } != DRIVE_FIXED {
            return None;
        }
        let mut file_system = [0u16; 16];
        unsafe { GetVolumeInformationW(root_ptr, None, None, None, None, Some(&mut file_system)) }
            .ok()?;
        if !String::from_utf16_lossy(&file_system)
            .trim_end_matches('\0')
            .eq_ignore_ascii_case("NTFS")
        {
            return None;
        }
        let max_bytes = policy::max_capacity_bytes(&volume_guid(&root_wide)?)?;

        let bin_root = Path::new(root).join("$Recycle.Bin");
        let bin_dir = bin_root.join(user_sid);
        // Shell creates the per-user directory with its own ACL; never create it here.
        if !is_plain_directory(&bin_root) || !is_plain_directory(&bin_dir) {
            return None;
        }
        if !existing_records_are_known(&bin_dir) {
            return None;
        }
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        unsafe { SHQueryRecycleBinW(root_ptr, &mut info) }.ok()?;
        Some(Self {
            bin_dir,
            max_bytes,
            used_bytes: u64::try_from(info.i64Size).ok()?,
        })
    }

    #[cfg(test)]
    pub(super) fn with_capacity(max_bytes: u64, used_bytes: u64) -> Self {
        Self {
            bin_dir: PathBuf::new(),
            max_bytes,
            used_bytes,
        }
    }
}

/// `X:\` of a drive-letter path, verbatim or not, of any length.
pub(super) fn drive_root(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let mut chars = text.strip_prefix(r"\\?\").unwrap_or(&text).chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':')).then(|| format!("{}:\\", letter.to_ascii_uppercase()))
}

/// The item must live on the drive's own volume, not on one mounted in a folder.
pub(super) fn is_on_volume(path: &Path, root: &str) -> bool {
    let mut volume_path = [0u16; 261];
    if unsafe { GetVolumePathNameW(PCWSTR(wide(path).as_ptr()), &mut volume_path) }.is_err() {
        return false;
    }
    let end = volume_path.iter().position(|&unit| unit == 0).unwrap_or(0);
    let volume_path = String::from_utf16_lossy(&volume_path[..end]);
    volume_path
        .strip_prefix(r"\\?\")
        .unwrap_or(&volume_path)
        .eq_ignore_ascii_case(root)
}

fn volume_guid(root_wide: &[u16]) -> Option<String> {
    let mut name = [0u16; 64];
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(root_wide.as_ptr()), &mut name) }.ok()?;
    let end = name.iter().position(|&unit| unit == 0)?;
    let name = String::from_utf16_lossy(&name[..end]);
    // `\\?\Volume{GUID}\` -> `{GUID}`
    let start = name.find('{')?;
    let end = name.find('}')?;
    (end > start).then(|| name[start..=end].to_string())
}

fn is_plain_directory(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| {
        metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
    })
}

/// Every sampled index record must parse as the version this module writes.
/// An empty bin is accepted: it carries no evidence of a different format.
fn existing_records_are_known(bin_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(bin_dir) else {
        return false;
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("$I"))
        .take(FORMAT_PROBE_RECORDS)
        .all(|entry| {
            let mut bytes = Vec::new();
            std::fs::File::open(entry.path())
                .and_then(|file| {
                    file.take(index_record::MAX_RECORD_LEN as u64 + 1)
                        .read_to_end(&mut bytes)
                })
                .is_ok()
                && index_record::decode(&bytes)
                    .is_some_and(|record| record.version == index_record::VERSION)
        })
}

pub(super) fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}
