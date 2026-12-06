//! Whether folder sizes are calculated on drives whose indexing is off.
//!
//! Without the index, a folder size needs a recursive local scan, which can be
//! slow and causes heavy disk activity. It is off by default on those drives;
//! the user can turn it on for all of them or per drive. Drives whose
//! indexing is on always have folder sizes.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use mtt_search_protocol::{drive_bit, drive_letters, drive_mask, ALL_DRIVES_MASK};

/// Preference key of the per-user setting.
pub const PREFERENCE_KEY: &str = "unindexed_drive_folder_sizes";

/// Folder sizes on drives whose indexing is off: a default for all of them,
/// and the drives that differ from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderSizeDrives {
    pub on_by_default: bool,
    /// One bit per drive letter, `A` is bit 0.
    pub exceptions: u32,
}

impl Default for FolderSizeDrives {
    fn default() -> Self {
        Self::all(false)
    }
}

impl FolderSizeDrives {
    pub fn all(on: bool) -> Self {
        Self {
            on_by_default: on,
            exceptions: 0,
        }
    }

    pub fn is_on(&self, letter: char) -> bool {
        drive_bit(letter).is_some_and(|bit| self.is_on_bit(bit))
    }

    fn is_on_bit(&self, bit: u32) -> bool {
        self.on_by_default != (self.exceptions & bit != 0)
    }

    pub fn all_on(&self) -> bool {
        self.on_by_default && self.exceptions == 0
    }

    pub fn with_drive(self, letter: char, on: bool) -> Self {
        let Some(bit) = drive_bit(letter) else {
            return self;
        };
        let exceptions = if on == self.on_by_default {
            self.exceptions & !bit
        } else {
            self.exceptions | bit
        };
        Self { exceptions, ..self }
    }

    pub fn to_preference(self) -> String {
        let default = if self.on_by_default { "on" } else { "off" };
        let exceptions: String = drive_letters(self.exceptions).into_iter().collect();
        format!("default={default};exceptions={exceptions}")
    }

    pub fn from_preference(value: &str) -> Self {
        let mut drives = Self::default();
        for part in value.split(';').map(str::trim) {
            if let Some(default) = part.strip_prefix("default=") {
                drives.on_by_default = default == "on";
            } else if let Some(letters) = part.strip_prefix("exceptions=") {
                drives.exceptions = drive_mask(&letters.chars().collect::<Vec<_>>());
            }
        }
        drives
    }

    fn pack(self) -> u64 {
        u64::from(self.exceptions & ALL_DRIVES_MASK) | (u64::from(self.on_by_default) << 32)
    }

    fn unpack(value: u64) -> Self {
        Self {
            on_by_default: value >> 32 != 0,
            exceptions: value as u32 & ALL_DRIVES_MASK,
        }
    }
}

/// Off by default, as `FolderSizeDrives::default()`.
static CURRENT: AtomicU64 = AtomicU64::new(0);

pub fn current() -> FolderSizeDrives {
    FolderSizeDrives::unpack(CURRENT.load(Ordering::Acquire))
}

pub fn set(drives: FolderSizeDrives) {
    CURRENT.store(drives.pack(), Ordering::Release);
}

/// Drives without folder sizes: indexing off and folder sizes not turned on.
pub fn unavailable_mask() -> u32 {
    let drives = current();
    let on = if drives.on_by_default {
        !drives.exceptions
    } else {
        drives.exceptions
    };
    crate::infrastructure::indexing_drives::disabled_mask() & !on
}

/// Whether folder sizes may be calculated and shown for `path`.
pub fn sizes_available(path: &Path) -> bool {
    let unavailable = unavailable_mask();
    // Common case: every drive has folder sizes, no path parsing needed.
    if unavailable == 0 {
        return true;
    }
    crate::infrastructure::windows::extract_drive_letter(path)
        .and_then(drive_bit)
        .is_none_or(|bit| unavailable & bit == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_applies_to_drives_without_an_exception() {
        let off = FolderSizeDrives::default();
        assert!(!off.is_on('D'));
        let one_on = off.with_drive('D', true);
        assert!(one_on.is_on('D'));
        assert!(!one_on.is_on('E'));
        assert_eq!(one_on.with_drive('D', false), off);

        let on = FolderSizeDrives::all(true);
        assert!(on.all_on());
        assert!(!on.with_drive('E', false).is_on('E'));
    }

    #[test]
    fn preference_round_trips() {
        let drives = FolderSizeDrives::all(false)
            .with_drive('D', true)
            .with_drive('X', true);
        assert_eq!(
            FolderSizeDrives::from_preference(&drives.to_preference()),
            drives
        );
        assert_eq!(
            FolderSizeDrives::from_preference(""),
            FolderSizeDrives::default()
        );
        assert_eq!(FolderSizeDrives::unpack(drives.pack()), drives);
    }
}
