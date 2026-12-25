//! Permanent cleanup acts on verified handles and never asks the Shell to
//! enumerate a folder again. A new child prevents removing its parent.

use super::{
    revalidate, shell_failure_reason, CheckedEntry, CleanupCandidate, LinkChanges, MeasureError,
    Rejection, RunOutcome,
};
use crate::infrastructure::windows::{file_in_use, shell_operations::delete_checked_entry};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Removal {
    /// A file can have names in several selected folders in the same run.
    pub links: LinkChanges,
    /// Includes removing an empty child, which also requires a view refresh.
    pub removed_bytes: Option<u64>,
    /// Removed names whose data still has another link on this volume.
    shared_bytes: u64,
    /// A lock acquired between verification and the second pass.
    pub(super) locked_child: Option<PathBuf>,
}

impl RunOutcome<'_> {
    /// A cancellation can leave some of the reviewed folder on disk.
    /// Return false to keep that candidate in the pending list.
    pub(super) fn remove_permanently(
        &mut self,
        item: &CleanupCandidate,
        safe_path: &Path,
        cutoff: Option<u64>,
        removal: &mut Removal,
        cancelled: &dyn Fn() -> bool,
    ) -> bool {
        let path = &item.path;
        let entry = match revalidate(safe_path, item, cutoff, Some(&removal.links), cancelled) {
            Ok(entry) => entry,
            Err(reason) => return self.rejected(path, reason),
        };
        let result = removal.remove(safe_path, entry, cancelled);
        // The remaining folder size is logical. Exclude bytes retained by
        // another link only from the credit for the removed names.
        if removal.shared_bytes > 0 {
            self.sizes
                .insert(path.clone(), item.size.saturating_sub(removal.shared_bytes));
        }
        if let Err(reason) = result {
            if let Some(removed) = removal.removed_bytes {
                self.partial(path, item.size.saturating_sub(removed));
            }
            if cancelled() {
                return false;
            }
            if let Some(child) = removal.locked_child.take() {
                return self.rejected(path, Rejection::LockedChild(child));
            }
            self.skip(path, reason);
        } else {
            self.deleted(path);
        }
        true
    }
}

impl Removal {
    pub fn remove(
        &mut self,
        path: &Path,
        entry: CheckedEntry,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        self.removed_bytes = None;
        self.shared_bytes = 0;
        self.locked_child = None;
        self.remove_branch(path, entry, cancelled)
    }

    /// Hold every parent while opening its checked children. Only the
    /// current branch has live handles, even for a very wide cache.
    fn remove_branch(
        &mut self,
        path: &Path,
        mut entry: CheckedEntry,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let observer = LinkChanges::observe(&entry);
        entry.check_unchanged().map_err(reason)?;
        if let Some(children) = entry.children.take() {
            for child in children {
                if cancelled() {
                    return Err("cancelled".into());
                }
                let child_path = path.join(&child.name);
                let result = child
                    .reopen(&child_path, &self.links)
                    .map_err(reason)
                    .and_then(|checked| self.remove_branch(&child_path, checked, cancelled));
                if let Err(reason) = result {
                    if reason == "in_use" && self.locked_child.is_none() {
                        self.locked_child = Some(child_path);
                    }
                    return Err(reason);
                }
            }
        }
        let _guard = file_in_use::before_unlink(entry.identity);
        if cancelled() {
            return Err("cancelled".into());
        }
        delete_checked_entry(&entry.handle, entry.read_only).map_err(|error| {
            error
                .raw_os_error()
                .map(|code| shell_failure_reason(code as u32))
                .unwrap_or_else(|| "unavailable".into())
        })?;
        self.removed_bytes = Some(self.removed_bytes.unwrap_or(0).saturating_add(entry.size));
        if entry.link_count > 1 {
            self.shared_bytes = self.shared_bytes.saturating_add(entry.size);
        }
        if let Some(observer) = observer {
            self.links.record(entry, observer);
        } else {
            drop(entry);
        }
        Ok(())
    }
}

fn reason(error: MeasureError) -> String {
    match error {
        MeasureError::InUse | MeasureError::LockedChild(_) => "in_use",
        MeasureError::AccessDenied => "access_denied",
        MeasureError::Unverified => "modified_since_scan",
    }
    .into()
}
