//! Per-drive status of the in-process index, for the Indexing settings page.

use super::UserSessionSearchIndex;

/// A drive indexed by this app instead of the search service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionVolumeStatus {
    pub drive_letter: char,
    pub files_indexed: u64,
    /// No scan has finished yet: nothing of the drive is searchable.
    pub scanning: bool,
    /// Nothing is searchable and the last scan failed; scans are retried.
    pub failed: bool,
}

impl UserSessionSearchIndex {
    pub fn volume_statuses(&self) -> Vec<SessionVolumeStatus> {
        // Volumes loaded from the cache appear before the first discovery
        // fills `active_letters`.
        let mut letters: Vec<char> = self
            .active_letters
            .iter()
            .chain(self.volumes.keys())
            .copied()
            .collect();
        letters.sort_unstable();
        letters.dedup();
        letters
            .into_iter()
            .map(|letter| {
                let volume = self.volumes.get(&letter);
                let failed = volume.is_none() && self.failed_scans.contains(&letter);
                SessionVolumeStatus {
                    drive_letter: letter,
                    files_indexed: volume.map_or(0, |volume| volume.live_paths.len() as u64),
                    scanning: volume.is_none() && !failed,
                    failed,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{empty_index, test_volume};

    #[test]
    fn reports_indexed_scanning_and_failed_drives() {
        let mut index = empty_index();
        index.active_letters.extend(['V', 'W', 'X']);
        index
            .volumes
            .insert('V', test_volume(&["a.txt", "b.txt"], false));
        index.failed_scans.insert('W');

        let statuses = index.volume_statuses();
        let status = |letter| {
            statuses
                .iter()
                .find(|status| status.drive_letter == letter)
                .cloned()
                .unwrap()
        };
        assert!(!status('V').scanning && !status('V').failed);
        assert!(status('V').files_indexed > 0);
        assert!(status('W').failed && !status('W').scanning);
        assert!(status('X').scanning && !status('X').failed);
    }

    #[test]
    fn drives_turned_off_leave_search_results_and_totals_at_once() {
        let mut index = empty_index();
        index
            .volumes
            .insert('J', test_volume(&["report.txt"], false));
        assert_eq!(index.search("report", 10).len(), 1);
        assert_eq!(index.total_indexed(), 1);

        crate::infrastructure::indexing_drives::mark_disabled_for_path(std::path::Path::new(
            r"J:\",
        ));
        assert!(index.search("report", 10).is_empty());
        assert_eq!(index.total_indexed(), 0);
        assert!(!index.has_indexed_items());
    }
}
