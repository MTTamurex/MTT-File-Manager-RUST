//! Authorization runs outside index locks. Check the same index, directory
//! tree and permissions again before returning data from a live lookup.
use super::IndexedVolume;
use crate::file_index::{IndexState, VolumeIndex};

pub(crate) struct AccessSnapshot {
    pub(crate) volume: IndexedVolume,
    version: (u64, u64),
    acl_epoch: u64,
}

impl AccessSnapshot {
    pub(crate) fn capture(index: &VolumeIndex) -> Self {
        Self {
            volume: IndexedVolume::of(index),
            version: index.exclusion_version(),
            acl_epoch: index.acl_epoch,
        }
    }

    pub(crate) fn current(&self, index: &VolumeIndex) -> bool {
        matches!(index.state, IndexState::Ready)
            && !index.journal_refresh_in_progress
            && self.volume.matches(index)
            && self.version == index.exclusion_version()
            && self.acl_epoch == index.acl_epoch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_volume_or_journal_change_invalidates_checks_even_with_the_same_serial() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        index.volume_id = r"\\?\Volume{00000000-0000-0000-0000-000000000001}\".into();
        let first = AccessSnapshot::capture(&index);
        assert!(first.current(&index));
        index.volume_id = r"\\?\Volume{00000000-0000-0000-0000-000000000002}\".into();
        assert!(!first.current(&index));
        let second = AccessSnapshot::capture(&index);
        index.journal_id = 1;
        assert!(!second.current(&index));
        let third = AccessSnapshot::capture(&index);
        index.journal_refresh_in_progress = true;
        assert!(!third.current(&index));
    }
}
