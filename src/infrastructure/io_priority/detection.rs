use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use parking_lot::Mutex;
use rustc_hash::FxHashMap;

use crate::infrastructure::virtual_drive_config::{self, DiskTypeOverride, VirtualDriveProbe};

/// What a drive letter is backed by, probed once per mount.
#[derive(Debug, Clone, Copy)]
struct DriveProfile {
    is_ssd: bool,
    source: DriveSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DriveSource {
    Physical,
    Virtual,
    Unknown,
}

impl DriveProfile {
    fn from_probe(available: bool, ssd: Option<bool>) -> Self {
        Self {
            // Keep the existing scheduling default when the device cannot
            // be opened. Parallel filesystem operations need positive evidence.
            is_ssd: ssd.unwrap_or(true),
            source: if available && ssd.is_some() {
                DriveSource::Physical
            } else {
                DriveSource::Unknown
            },
        }
    }

    fn physical_ssd(self) -> bool {
        self.source == DriveSource::Physical && self.is_ssd
    }
}

pub(in crate::infrastructure) fn confirmed_physical_ssd(letter: char) -> bool {
    drive_profile(letter.to_ascii_uppercase()).physical_ssd()
}

/// Cache of drive profiles (drive letter -> profile).
static DRIVE_PROFILE_CACHE: OnceLock<Mutex<FxHashMap<char, DriveProfile>>> = OnceLock::new();

/// Bumped on every invalidation so a probe that raced with a mount or a
/// configuration change does not store its outdated result.
static PROFILE_EPOCH: AtomicU64 = AtomicU64::new(0);

fn get_profile_cache() -> &'static Mutex<FxHashMap<char, DriveProfile>> {
    DRIVE_PROFILE_CACHE.get_or_init(|| Mutex::new(FxHashMap::default()))
}

fn extract_drive_letter(path: &Path) -> Option<char> {
    path.to_str()
        .and_then(|s| {
            if s.len() >= 2 && s.chars().nth(1) == Some(':') {
                s.chars().next()
            } else {
                None
            }
        })
        .map(|c| c.to_ascii_uppercase())
}

fn drive_profile(drive_letter: char) -> DriveProfile {
    if let Some(&profile) = get_profile_cache().lock().get(&drive_letter) {
        return profile;
    }
    let epoch = PROFILE_EPOCH.load(Ordering::Acquire);
    let (profile, conclusive) = determine_profile(drive_letter);
    if conclusive {
        let mut cache = get_profile_cache().lock();
        if PROFILE_EPOCH.load(Ordering::Acquire) == epoch {
            cache.insert(drive_letter, profile);
        }
    }
    profile
}

fn cached_profile(path: &Path) -> Option<DriveProfile> {
    let drive_letter = extract_drive_letter(path)?;
    get_profile_cache().lock().get(&drive_letter).copied()
}

/// Checks whether a path belongs to a virtual drive.
pub(super) fn is_virtual_drive_path(path: &Path) -> bool {
    if path
        .to_str()
        .map(|s| s.to_lowercase().starts_with(r"\\cryptomator-vault\"))
        .unwrap_or(false)
    {
        return true;
    }

    extract_drive_letter(path)
        .is_some_and(|letter| drive_profile(letter).source == DriveSource::Virtual)
}

/// Non-blocking virtual-drive check from the cached profile only.
pub(super) fn try_is_virtual_cached(path: &Path) -> Option<bool> {
    cached_profile(path).map(|profile| profile.source == DriveSource::Virtual)
}

/// Detect if a path is on an SSD (no seek penalty) or HDD (has seek penalty).
pub(super) fn is_ssd(path: &Path) -> bool {
    // Assume SSD for network paths, etc.
    extract_drive_letter(path).is_none_or(|letter| drive_profile(letter).is_ssd)
}

/// Whether lowering the calling thread's I/O priority eases disk contention.
///
/// Virtual drives forward each request to a user-mode filesystem process
/// that does the real disk I/O at its own priority, so background mode only
/// slows the caller there.
pub(super) fn background_io_useful(path: &Path) -> bool {
    extract_drive_letter(path).is_some_and(|letter| {
        let profile = drive_profile(letter);
        !profile.is_ssd && profile.source != DriveSource::Virtual
    })
}

/// Non-blocking cache lookup for disk type.
/// Returns:
/// - Some(is_ssd) when cached
/// - None when drive is unknown (caller may choose a safe fallback without probing)
pub(super) fn try_is_ssd_cached(path: &Path) -> Option<bool> {
    cached_profile(path).map(|profile| profile.is_ssd)
}

/// The drive's profile, and whether it may be cached. A volume that did not
/// answer (not mounted yet, no media) is probed again on next use, so a
/// vault mounted later is never mistaken for a plain disk.
fn determine_profile(drive_letter: char) -> (DriveProfile, bool) {
    if let Some(override_type) = virtual_drive_config::get_drive_override(drive_letter) {
        let profile = DriveProfile {
            is_ssd: override_type == DiskTypeOverride::SSD,
            source: DriveSource::Virtual,
        };
        return (profile, true);
    }

    match virtual_drive_config::probe_virtual_drive(drive_letter) {
        VirtualDriveProbe::Virtual(drive) => {
            let profile = DriveProfile {
                // Default to SSD when the backing disk is unknown (safe default).
                is_ssd: auto_detect_virtual_is_ssd(drive_letter, &drive.label).unwrap_or(true),
                source: DriveSource::Virtual,
            };
            (profile, true)
        }
        probe => {
            let available = probe == VirtualDriveProbe::NotVirtual;
            let ssd = query_disk_seek_penalty(drive_letter);
            (DriveProfile::from_probe(available, ssd), available)
        }
    }
}

/// Disk type of the physical drive holding the Cryptomator vault mounted at
/// `drive_letter` (with volume label `volume_label`), or `None` when it
/// cannot be resolved to a local disk.
pub(super) fn auto_detect_virtual_is_ssd(drive_letter: char, volume_label: &str) -> Option<bool> {
    let vault = crate::infrastructure::cryptomator_settings::vault_path_for_drive(
        drive_letter,
        volume_label,
    )?;
    let backing = crate::infrastructure::cryptomator_settings::path_drive_letter(&vault)?;
    if backing == drive_letter.to_ascii_uppercase()
        || virtual_drive_config::detect_virtual_drive(backing).is_some()
    {
        return None;
    }
    let is_ssd = query_disk_seek_penalty(backing).unwrap_or(true);
    log::debug!(
        "[DISK-DETECT] Virtual drive {}: vault on drive {}, is_ssd={}",
        drive_letter,
        backing,
        is_ssd
    );
    Some(is_ssd)
}

/// Invalidate cache for a specific drive (configuration change, mount or unmount).
pub(super) fn invalidate_drive_cache(drive_letter: char) {
    let mut cache = get_profile_cache().lock();
    PROFILE_EPOCH.fetch_add(1, Ordering::AcqRel);
    cache.remove(&drive_letter.to_ascii_uppercase());
}

/// True only for a successful no-seek-penalty reply. None when the
/// device cannot be opened, as can happen on mapped drives.
fn query_disk_seek_penalty(drive_letter: char) -> Option<bool> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Ioctl::IOCTL_STORAGE_QUERY_PROPERTY;
    use windows::Win32::System::IO::DeviceIoControl;

    let device_path = format!("\\\\.\\{}:", drive_letter);
    let wide_path: Vec<u16> = device_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let handle = CreateFileW(
            PCWSTR(wide_path.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        );

        let handle = match handle {
            Ok(h) if h != INVALID_HANDLE_VALUE => h,
            _ => return None,
        };

        const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: u32 = 7;
        const PROPERTY_STANDARD_QUERY: u32 = 0;

        #[repr(C)]
        struct StoragePropertyQuery {
            property_id: u32,
            query_type: u32,
            additional_parameters: [u8; 1],
        }

        #[repr(C)]
        struct DeviceSeekPenaltyDescriptor {
            version: u32,
            size: u32,
            incurs_seek_penalty: u8,
        }

        let query = StoragePropertyQuery {
            property_id: STORAGE_DEVICE_SEEK_PENALTY_PROPERTY,
            query_type: PROPERTY_STANDARD_QUERY,
            additional_parameters: [0],
        };

        let mut result = DeviceSeekPenaltyDescriptor {
            version: 0,
            size: 0,
            incurs_seek_penalty: 1,
        };

        let mut bytes_returned: u32 = 0;

        let success = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&query as *const _ as *const std::ffi::c_void),
            std::mem::size_of::<StoragePropertyQuery>() as u32,
            Some(&mut result as *mut _ as *mut std::ffi::c_void),
            std::mem::size_of::<DeviceSeekPenaltyDescriptor>() as u32,
            Some(&mut bytes_returned),
            None,
        );

        let _ = CloseHandle(handle);

        if success.is_ok() && bytes_returned as usize >= std::mem::size_of_val(&result) {
            let is_ssd = result.incurs_seek_penalty == 0;
            log::debug!(
                "[DISK-DETECT] Drive {}: DeviceIoControl succeeded, is_ssd={}",
                drive_letter,
                is_ssd
            );
            Some(is_ssd)
        } else {
            // Query failed - default to HDD for safer performance behavior on unknown devices.
            Some(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_access_requires_a_confirmed_physical_ssd() {
        assert!(DriveProfile::from_probe(true, Some(true)).physical_ssd());
        assert!(!DriveProfile::from_probe(true, Some(false)).physical_ssd());
        assert!(!DriveProfile::from_probe(false, Some(true)).physical_ssd());
        let inaccessible = DriveProfile::from_probe(true, None);
        assert!(inaccessible.is_ssd);
        assert!(!inaccessible.physical_ssd());
        let virtual_ssd = DriveProfile {
            is_ssd: true,
            source: DriveSource::Virtual,
        };
        assert!(!virtual_ssd.physical_ssd());
    }
}
