use crate::volume_indices::{self, VolumeIndexHandle};

use super::{volume_ids_match, VolumeLifecycle, VolumeUseGuard};

/// A request searches only these handles, keeping their I/O leases until all
/// filesystem authorization checks have finished. Suspended volumes are absent.
/// Handles are sorted by drive letter, the order search cursors resume in.
pub(crate) struct VolumeSearchAccess {
    handles: Vec<VolumeIndexHandle>,
    _guards: Vec<VolumeUseGuard>,
}

impl VolumeSearchAccess {
    pub(crate) fn handles(&self) -> &[VolumeIndexHandle] {
        &self.handles
    }

    pub(crate) fn find_handle(&self, drive_letter: char) -> Option<&VolumeIndexHandle> {
        self.handles
            .iter()
            .find(|handle| handle.read().drive_letter == drive_letter)
    }
}

impl VolumeLifecycle {
    pub(crate) fn acquire_search_access(&self) -> super::VolumeSearchAccess {
        let runtimes = self.runtimes.lock();
        let mut volumes = Vec::new();
        for handle in volume_indices::snapshot_handles(&self.indices) {
            let index = handle.read();
            let drive_letter = index.drive_letter;
            let Some(runtime) = runtimes.get(&drive_letter) else {
                continue;
            };
            if !volume_ids_match(&runtime.volume_id, &index.volume_id)
                || runtime.volume_serial != index.volume_serial
            {
                continue;
            }
            let Some(guard) = runtime.usage.acquire() else {
                continue;
            };
            drop(index);
            volumes.push((drive_letter, handle, guard));
        }
        volumes.sort_by_key(|(drive_letter, _, _)| drive_letter.to_ascii_uppercase());
        let (handles, guards) = volumes
            .into_iter()
            .map(|(_, handle, guard)| (handle, guard))
            .unzip();
        VolumeSearchAccess {
            handles,
            _guards: guards,
        }
    }
}
