//! General tab facts for a drive root.
use super::wide;
use crate::infrastructure::windows::DriveType;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeInformationW};

#[derive(Clone, Debug)]
pub struct DriveFacts {
    /// `X:\`
    pub root: String,
    pub label: String,
    pub file_system: String,
    pub kind: DriveType,
    pub total: u64,
    pub free: u64,
}

impl DriveFacts {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    pub fn letter(&self) -> Option<char> {
        self.root
            .chars()
            .next()
            .filter(|letter| letter.is_ascii_alphabetic())
    }
}

pub fn read(path: &Path) -> Option<DriveFacts> {
    let root = super::super::normalize_drive_root_path(path)?;
    let root_wide = wide::text(&root);
    let mut label = vec![0u16; 261];
    let mut file_system = vec![0u16; 261];
    // SAFETY: NUL-terminated root; output buffers are passed as slices.
    let has_volume = unsafe {
        GetVolumeInformationW(
            PCWSTR(root_wide.as_ptr()),
            Some(&mut label),
            None,
            None,
            None,
            Some(&mut file_system),
        )
        .is_ok()
    };
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: NUL-terminated root and valid out pointers.
    let _ = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(root_wide.as_ptr()),
            None,
            Some(&mut total),
            Some(&mut free),
        )
    };
    Some(DriveFacts {
        kind: super::super::system_info::detect_drive_type(&root),
        label: if has_volume {
            wide::until_nul(&label)
        } else {
            String::new()
        },
        file_system: if has_volume {
            wide::until_nul(&file_system)
        } else {
            String::new()
        },
        root,
        total,
        free,
    })
}

/// Opens Windows Disk Cleanup for the drive.
pub fn launch_disk_cleanup(facts: &DriveFacts) -> std::io::Result<()> {
    let letter = facts
        .letter()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    std::process::Command::new("cleanmgr.exe")
        .arg(format!("/d{letter}"))
        .spawn()
        .map(drop)
}
