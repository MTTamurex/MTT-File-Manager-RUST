//! Reconcile selected identities against their bin data files or, for entries
//! without physical bin files, a fresh read-only Shell enumeration.
use super::{identity, tracking::Tracking};
use crate::infrastructure::windows::recycle_bin::entries;
use crate::infrastructure::windows::recycle_bin::{self, RecycleBinShellItem};
use std::collections::HashSet;
use std::path::Path;
use windows::core::Result;

#[derive(Clone)]
pub(super) struct Snapshot {
    // Parsing names identify namespace entries, not their original display names.
    // Keep them only in memory; never log names or paths.
    names: Vec<Option<String>>,
}

impl Snapshot {
    pub(super) fn capture(items: &[RecycleBinShellItem]) -> Self {
        Self {
            names: items
                .iter()
                .map(|item| identity::parsing_name(&item.item))
                .collect(),
        }
    }

    pub(super) fn reconcile(&self, tracking: &Tracking) {
        self.reconcile_until(tracking, || false);
    }

    /// The final verification: every entry is checked again.
    pub(super) fn reconcile_until(&self, tracking: &Tracking, stopped: impl Fn() -> bool) {
        self.check(tracking, stopped, false);
    }

    /// A live observation during the removal: entries already confirmed as
    /// removed are not checked again, so a large selection does not keep the
    /// disk busy while it is being emptied. The final verification still
    /// checks them all.
    pub(super) fn observe(&self, tracking: &Tracking, stopped: impl Fn() -> bool) {
        self.check(tracking, stopped, true);
    }

    fn check(&self, tracking: &Tracking, stopped: impl Fn() -> bool, skip_removed: bool) {
        // Verification is read-only and must also run after cancellation to
        // count removals made before the operation stopped.
        self.reconcile_until_with(tracking, &stopped, skip_removed, || {
            recycle_bin::enumerate_recycle_bin_shell_items(&stopped)
                .map(|items| Self::capture(&items))
        });
    }

    fn reconcile_until_with(
        &self,
        tracking: &Tracking,
        stopped: impl Fn() -> bool,
        skip_removed: bool,
        enumerate: impl FnOnce() -> Result<Self>,
    ) {
        // An enumeration walks the whole bin; checking the selected entries'
        // own data files costs only the selection.
        if let Some(data) = self.entry_data() {
            return reconcile_data(tracking, &data, stopped, skip_removed);
        }
        // For a mixed selection, verify the physical entries even if the
        // subsequent Shell enumeration is interrupted or unavailable.
        for index in 0..self.names.len() {
            if stopped() {
                return;
            }
            if let Some(data) = self.data_entry(index) {
                reconcile_file(tracking, index, data, skip_removed);
            }
        }
        self.reconcile_with(tracking, enumerate);
    }

    /// The data entry of the selected entry at `index`, if it is physical.
    pub(super) fn data_entry(&self, index: usize) -> Option<&Path> {
        entries::data_entry(self.names.get(index)?.as_deref()?)
    }

    pub(super) fn settle_indexes(&self, tracking: &Tracking) {
        let data = self.names.iter().enumerate().filter_map(|(index, name)| {
            let data = entries::data_entry(name.as_deref()?)?;
            Some((data, tracking.index_handled(index)))
        });
        recycle_bin::index_cleanup::settle_tracked(data);
    }

    /// Present only when every selected name is a physical bin entry.
    fn entry_data(&self) -> Option<Vec<&Path>> {
        self.names
            .iter()
            .map(|name| entries::data_entry(name.as_deref()?))
            .collect()
    }

    fn reconcile_with(&self, tracking: &Tracking, enumerate: impl FnOnce() -> Result<Self>) {
        let remaining = match enumerate() {
            Ok(remaining) => remaining,
            Err(error) => {
                // Failed/partial enumeration is not evidence that items vanished.
                if super::tracking::is_cancellation(error.code()) {
                    return;
                }
                log::warn!(
                    "[RecycleBin] Final verification unavailable: hresult=0x{:08X}",
                    error.code().0 as u32
                );
                return;
            }
        };
        let complete_identities = remaining.names.iter().all(Option::is_some);
        let remaining_names: HashSet<_> =
            remaining.names.iter().filter_map(Option::as_ref).collect();
        for (index, name) in self.names.iter().enumerate() {
            // Shell may omit a data file that is still pending deletion.
            if self.data_entry(index).is_some() {
                continue;
            }
            let present = name.as_ref().map(|name| remaining_names.contains(name));
            if present == Some(true) {
                tracking.reconcile_item(index, true);
            } else if remaining.names.is_empty() || (complete_identities && present == Some(false))
            {
                // New, unrelated items do not affect the selected roots. Unknown
                // remaining identities prevent inferring absence from a mismatch.
                tracking.reconcile_item(index, false);
            }
        }
    }
}

/// Shell stops listing an entry once its data file is gone; a permanent
/// removal through `IFileOperation` leaves the index file behind, so the index
/// file proves nothing. A data file still present counts as present even
/// without its index file: at worst a removal is unconfirmed, never invented.
/// An unreadable data file proves neither presence nor absence.
fn reconcile_data(
    tracking: &Tracking,
    data: &[&Path],
    stopped: impl Fn() -> bool,
    skip_removed: bool,
) {
    for (index, data) in data.iter().enumerate() {
        if stopped() {
            return;
        }
        reconcile_file(tracking, index, data, skip_removed);
    }
}

fn reconcile_file(tracking: &Tracking, index: usize, data: &Path, skip_removed: bool) {
    if skip_removed && tracking.is_removed(index) {
        return;
    }
    match exists(data) {
        Some(true) => tracking.reconcile_item(index, true),
        Some(false) => tracking.confirm_gone(index),
        None => {}
    }
}

pub(super) fn exists(path: &Path) -> Option<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Some(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests;
