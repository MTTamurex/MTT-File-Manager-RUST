//! PreCopyItem/PreMoveItem see conflicts that appeared while the operation
//! was queued or earlier roots were running. The check cannot reserve a name:
//! another writer can still occupy it between Pre* and publication.
use super::comparable_path;
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows::core::PCWSTR;

pub(super) struct Occupancy(Mutex<Observations>);

struct Observations {
    // Pre* and Post* both look up the same original requested path.
    checked: HashSet<PathBuf>,
    occupied: HashSet<String>,
}

fn destination(source: &Path, mut folder: PathBuf, name: &[u16]) -> Option<PathBuf> {
    if name.is_empty() {
        folder.push(source.file_name()?);
    } else {
        let name = OsString::from_wide(name);
        // A proposed name must identify one child of psiDestinationFolder.
        if Path::new(&name).file_name() != Some(name.as_os_str()) {
            return None;
        }
        folder.push(name);
    }
    Some(folder)
}

impl Occupancy {
    pub(super) fn new(occupied: HashSet<String>) -> Self {
        Self(Mutex::new(Observations {
            checked: HashSet::new(),
            occupied,
        }))
    }

    /// # Safety
    /// `name` must be null or a terminated string valid for this callback.
    pub(super) unsafe fn observe(&self, source: PathBuf, folder: Option<PathBuf>, name: &PCWSTR) {
        let name = if name.is_null() {
            &[][..]
        } else {
            // SAFETY: The Shell owns this string for the duration of Pre*.
            unsafe { name.as_wide() }
        };
        let Some(target) = folder.and_then(|folder| destination(&source, folder, name)) else {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .checked
                .remove(&source);
            return;
        };
        // Probe the entry itself, including dangling links, outside the lock.
        let free = matches!(std::fs::symlink_metadata(&target),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound);
        let mut observations = self.0.lock().unwrap_or_else(|e| e.into_inner());
        observations.checked.insert(source);
        if !free {
            observations.occupied.insert(comparable_path(&target));
        }
    }

    pub(super) fn check_report(&self, source: &Path, actual: &Path) {
        let mut observations = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Exclude the occupied name only: Keep Both can publish a different
        // new name. Without a usable Pre* we cannot establish either case.
        if !observations.checked.contains(source) {
            observations.occupied.insert(comparable_path(actual));
        }
    }

    pub(super) fn take_exclusions(&self) -> HashSet<String> {
        let mut observations = self.0.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut observations.occupied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use windows::core::w;

    #[test]
    fn each_pre_checks_its_own_destination_and_keeps_conflicts_by_name() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path();
        let source = folder.join("source");
        let before = Occupancy::new(HashSet::from([comparable_path(
            &folder.join("initial.bin"),
        )]));
        let observe = |original: &str, name: PCWSTR| {
            // SAFETY: The inputs below are null or static, terminated strings.
            unsafe { before.observe(source.join(original), Some(folder.to_owned()), &name) };
        };
        observe("new.bin", PCWSTR::null());
        fs::write(folder.join("new.bin"), b"published").unwrap();
        before.check_report(&source.join("new.bin"), &folder.join("new.bin"));
        // Other names become occupied while the first item is processed.
        fs::create_dir(folder.join("merged")).unwrap();
        fs::write(folder.join("file.bin"), b"existing").unwrap();
        fs::write(folder.join("chosen.bin"), b"existing").unwrap();
        observe("merged", PCWSTR::null());
        observe("file.bin", w!(""));
        observe("different.bin", w!("chosen.bin"));
        before.check_report(&source.join("merged"), &folder.join("merged"));
        before.check_report(&source.join("file.bin"), &folder.join("file (2).bin"));
        before.check_report(&source.join("different.bin"), &folder.join("chosen.bin"));
        assert_eq!(
            before.take_exclusions(),
            HashSet::from(
                ["initial.bin", "merged", "file.bin", "chosen.bin"]
                    .map(|name| comparable_path(&folder.join(name)))
            )
        );
    }

    #[test]
    fn failed_metadata_or_missing_destination_cannot_authorize_a_transfer() {
        let temp = tempfile::tempdir().unwrap();
        let invalid = temp.path().join("invalid\0folder");
        let source = temp.path().join("source.bin");
        let unknown = temp.path().join("unknown.bin");
        let before = Occupancy::new(HashSet::new());
        // SAFETY: Both name pointers are null.
        unsafe {
            before.observe(source.clone(), Some(invalid.clone()), &PCWSTR::null());
            before.observe(unknown.clone(), None, &PCWSTR::null());
        }
        let target = invalid.join("source.bin");
        let actual = temp.path().join("actual.bin");
        before.check_report(&source, &target);
        before.check_report(&unknown, &actual);
        let excluded = before.take_exclusions();
        assert!(excluded.contains(&comparable_path(&target)));
        assert!(excluded.contains(&comparable_path(&actual)));
    }
}
