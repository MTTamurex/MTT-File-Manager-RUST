//! Per-volume facts needed before writing into the Recycle Bin directly.

use super::{index_record, policy};
use crate::infrastructure::windows::relative_file::Directory;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_TRAVERSE, READ_CONTROL,
};
use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};

const DRIVE_FIXED: u32 = 3;
/// How many existing index files must agree with the written format.
pub(super) const SAMPLED_INDEX_FILES: usize = 5;

pub(super) struct VolumeContext {
    destination: Arc<Destination>,
    max_bytes: u64,
    /// Bin occupancy reported by Shell at load plus items recycled since.
    used_bytes: u64,
}

/// The user directory and its parent stay pinned across worker reservations.
/// A drive change cannot redirect an in-flight write to a different volume.
pub(super) struct Destination {
    pub(super) path: PathBuf,
    pub(super) directory: Directory,
    _parent: Directory,
}

impl Destination {
    fn open(root: &Path, user_sid: &str) -> Option<Self> {
        let drive = Directory::open_root(root).ok()?;
        let parent = drive
            .existing_child("$Recycle.Bin".as_ref(), FILE_TRAVERSE)
            .ok()?;
        let directory = parent
            .existing_child(
                user_sid.as_ref(),
                READ_CONTROL | FILE_LIST_DIRECTORY | FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY,
            )
            .ok()?;
        if !super::owner::private_to(directory.file(), user_sid) {
            return None;
        }
        Some(Self {
            directory,
            path: root.join("$Recycle.Bin").join(user_sid),
            _parent: parent,
        })
    }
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
    ) -> Option<Arc<Destination>> {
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
        Some(Arc::clone(&context.destination))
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
        self.context = None;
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
        let reported = file_system.split(|&unit| unit == 0).next()?;
        if !reported.iter().copied().eq("NTFS".encode_utf16()) {
            return None;
        }
        let max_bytes = policy::max_capacity_bytes(&volume_guid(&root_wide)?)?;

        // Shell creates the per-user directory with its own ACL; never create it here.
        let destination = Destination::open(Path::new(root), user_sid)?;
        if !existing_records_are_known(&destination.path) {
            return None;
        }
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        unsafe { SHQueryRecycleBinW(root_ptr, &mut info) }.ok()?;
        Some(Self {
            destination: Arc::new(destination),
            max_bytes,
            used_bytes: u64::try_from(info.i64Size).ok()?,
        })
    }

    #[cfg(test)]
    pub(super) fn with_capacity(bin: &Path, max_bytes: u64, used_bytes: u64) -> Self {
        Self {
            destination: Arc::new(Destination {
                directory: Directory::open_root(bin).unwrap(),
                path: bin.to_owned(),
                _parent: Directory::open_root(bin.parent().unwrap()).unwrap(),
            }),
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

/// The braced identifier that names the volume's per-user bin settings key.
fn volume_guid(root_wide: &[u16]) -> Option<String> {
    let mut name = [0u16; 64];
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(root_wide.as_ptr()), &mut name) }.ok()?;
    let length = name.iter().take_while(|&&unit| unit != 0).count();
    let name = String::from_utf16(&name[..length]).ok()?;
    braced_guid(&name).map(str::to_owned)
}

/// `{…}` out of a `\\?\Volume{…}\` volume name; `None` for any other shape.
pub(super) fn braced_guid(volume_name: &str) -> Option<&str> {
    let guid = volume_name
        .strip_prefix(r"\\?\Volume")?
        .strip_suffix('\\')?;
    let well_formed = guid.len() == 38
        && guid.starts_with('{')
        && guid.ends_with('}')
        && guid[1..37]
            .chars()
            .all(|character| character == '-' || character.is_ascii_hexdigit());
    well_formed.then_some(guid)
}

/// The first index files found must all be well-formed and of the format
/// this module writes. A bin without index files has nothing to contradict
/// it; an unreadable directory entry ends the check as a mismatch.
pub(super) fn existing_records_are_known(bin_dir: &Path) -> bool {
    let Ok(listing) = std::fs::read_dir(bin_dir) else {
        return false;
    };
    let mut agreeing = 0;
    for listed in listing {
        let Ok(listed) = listed else {
            return false;
        };
        if !is_index_file_name(&listed.file_name()) {
            continue;
        }
        if !uses_written_format(&listed.path()) {
            return false;
        }
        agreeing += 1;
        if agreeing == SAMPLED_INDEX_FILES {
            break;
        }
    }
    true
}

fn is_index_file_name(name: &std::ffi::OsStr) -> bool {
    let mut units = name.encode_wide();
    units.next() == Some(u16::from(b'$')) && units.next() == Some(u16::from(b'I'))
}

fn uses_written_format(index_file: &Path) -> bool {
    let Ok(file) = std::fs::File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(index_file)
    else {
        return false;
    };
    if !file.metadata().is_ok_and(|meta| {
        meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
    }) {
        return false;
    };
    let mut contents = Vec::new();
    let limit = index_record::MAX_RECORD_LEN as u64 + 1;
    file.take(limit).read_to_end(&mut contents).is_ok()
        && index_record::decode(&contents)
            .is_some_and(|entry| entry.format == index_record::VERSION)
}

pub(super) fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::delete_engine::recycle::direct::owner::tests::create_folder;
    use crate::infrastructure::windows::relative_file::test_junction;

    #[test]
    fn reservations_pin_the_private_directory_and_its_parent_until_released() {
        let temp = tempfile::tempdir().unwrap();
        let sid = crate::infrastructure::windows::folder_access::process_user_sid().unwrap();
        let root = temp.path();
        let parent = root.join("$Recycle.Bin");
        let account = parent.join(&sid);
        assert!(Destination::open(root, &sid).is_none());
        assert!(!parent.exists());
        std::fs::create_dir(&parent).unwrap();
        create_folder(&account, "");
        let bin = Destination::open(root, &sid).unwrap();
        assert!(std::fs::rename(&account, parent.join("moved")).is_err());
        assert!(std::fs::rename(&parent, root.join("other")).is_err());
        drop(bin);
        std::fs::rename(&account, parent.join("moved")).unwrap();
        create_folder(&account, "(A;;FW;;;WD)");
        assert!(Destination::open(root, &sid).is_none());
        std::fs::rename(&account, parent.join("permissive")).unwrap();
        test_junction(&account, &parent.join("moved")).unwrap();
        assert!(Destination::open(root, &sid).is_none());
    }
}
