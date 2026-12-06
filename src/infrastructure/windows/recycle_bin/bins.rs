//! This account's per-volume bin directories, and a cheap fingerprint of
//! what they hold.
use super::purge;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetLogicalDrives, GetVolumeNameForVolumeMountPointW,
};
use windows::Win32::System::Diagnostics::Debug::{
    SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
};

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

/// `X:\$Recycle.Bin\<account>` of every fixed or removable volume that has
/// one as a plain directory. A drive letter must be the root of a volume: a
/// `subst` letter reports its target's drive type, but its `$Recycle.Bin` is
/// an ordinary folder. A volume reached through several letters is read once.
/// Callers probing removable drives hold a `CriticalErrorsSilenced`.
pub(crate) fn bin_directories(account: &str) -> Vec<PathBuf> {
    // SAFETY: no arguments; returns a bit mask of drive letters.
    let drives = unsafe { GetLogicalDrives() };
    let mut volumes = HashSet::new();
    (0..26u8)
        .filter(|bit| drives & (1 << bit) != 0)
        .map(|bit| format!("{}:\\", char::from(b'A' + bit)))
        .filter(|root| {
            let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
            // SAFETY: `wide` is a NUL-terminated root path.
            let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
            (kind == DRIVE_FIXED || kind == DRIVE_REMOVABLE)
                && volume_name(&wide).is_some_and(|volume| volumes.insert(volume))
        })
        .map(|root| Path::new(&root).join("$Recycle.Bin").join(account))
        .filter(|bin| purge::bin_is_plain(bin))
        .collect()
}

/// The `\\?\Volume{…}\` name of a volume root; `None` for anything else.
fn volume_name(root: &[u16]) -> Option<String> {
    let mut name = [0u16; 64];
    // SAFETY: `root` is NUL-terminated; `name` is a writable buffer.
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut name) }.ok()?;
    let length = name.iter().position(|&unit| unit == 0)?;
    String::from_utf16(&name[..length]).ok()
}

/// A hash of the names, sizes and modification times of the entries in this
/// account's bin directories. Shell reports a bin directory as updated far
/// more often than its content changes; an unchanged fingerprint means there
/// is nothing to reload. `None` when it cannot be computed whole.
pub(crate) fn fingerprint() -> Option<u64> {
    let _silenced = CriticalErrorsSilenced::new();
    let account = crate::infrastructure::windows::folder_access::process_user_sid()?;
    let mut entries = Vec::new();
    for bin in bin_directories(&account) {
        entries.extend(listing(&bin)?);
    }
    Some(hash_listing(entries))
}

fn listing(bin: &Path) -> Option<Vec<(String, u64, Option<SystemTime>)>> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(bin).ok()? {
        let entry = entry.ok()?;
        let metadata = entry.metadata().ok()?;
        entries.push((
            entry.path().to_string_lossy().to_lowercase(),
            metadata.len(),
            metadata.modified().ok(),
        ));
    }
    Some(entries)
}

fn hash_listing(mut entries: Vec<(String, u64, Option<SystemTime>)>) -> u64 {
    entries.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    entries.hash(&mut hasher);
    hasher.finish()
}

/// Probing a removable drive without media must fail quietly, not open the
/// system's "no disk in drive" box. Thread-scoped; the previous mode returns
/// on drop.
pub(crate) struct CriticalErrorsSilenced(Option<THREAD_ERROR_MODE>);

impl CriticalErrorsSilenced {
    pub(crate) fn new() -> Self {
        let mut previous = THREAD_ERROR_MODE(0);
        // SAFETY: changes only this thread's error mode; `previous` is writable.
        let set = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut previous)) };
        Self(set.is_ok().then_some(previous))
    }
}

impl Drop for CriticalErrorsSilenced {
    fn drop(&mut self) {
        if let Some(previous) = self.0 {
            // SAFETY: restores this thread's earlier error mode.
            let _ = unsafe { SetThreadErrorMode(previous, None) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fingerprint_follows_content_not_listing_order() {
        let directory = tempfile::tempdir().unwrap();
        let read = || hash_listing(listing(directory.path()).unwrap());
        std::fs::write(directory.path().join("$RONE.txt"), b"one").unwrap();
        std::fs::write(directory.path().join("$IONE.txt"), b"index").unwrap();
        let before = read();
        assert_eq!(read(), before);
        assert_eq!(
            hash_listing(vec![("b".into(), 1, None), ("a".into(), 2, None)]),
            hash_listing(vec![("a".into(), 2, None), ("b".into(), 1, None)])
        );
        std::fs::write(directory.path().join("$RTWO.txt"), b"two").unwrap();
        let added = read();
        assert_ne!(added, before);
        std::fs::write(directory.path().join("$RTWO.txt"), b"longer").unwrap();
        assert_ne!(read(), added);
        assert!(listing(&directory.path().join("missing")).is_none());
    }
}
