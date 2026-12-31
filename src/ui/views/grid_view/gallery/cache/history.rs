//! Reuse measured widths on a tab round trip. The projection identifies the
//! exact item order; a filter, sort or replacement listing gets a new one.
use super::{Cache, FileEntry, GroupProjection, Listing};
use std::sync::{Arc, Weak};

// At most 4 MiB of inactive aspect ratios per physical panel.
const MAX_RATIOS: usize = 1024 * 1024;

#[derive(Clone)]
pub(super) struct Saved {
    projection: Weak<GroupProjection>,
    listing: Listing,
    ratios: Vec<f32>,
}

impl Cache {
    fn remember_ratios(&mut self) {
        let Some(listing) = self.listing.take() else {
            return;
        };
        let saved = Saved {
            projection: std::mem::take(&mut self.projection),
            listing,
            ratios: std::mem::take(&mut self.ratios),
        };
        self.history.insert(0, saved);
    }

    fn prune_history(&mut self) {
        let mut remaining = MAX_RATIOS;
        self.history.retain(|entry| {
            if entry.projection.strong_count() == 0 || entry.ratios.len() > remaining {
                return false;
            }
            remaining -= entry.ratios.len();
            true
        });
    }

    pub(super) fn hide(&mut self) {
        if self.listing.is_some() {
            self.remember_ratios();
            self.prune_history();
            *self = Self {
                history: std::mem::take(&mut self.history),
                ..Self::default()
            };
        }
    }

    pub(super) fn switch_ratios(
        &mut self,
        listing: Listing,
        projection: &Arc<GroupProjection>,
        items: &[FileEntry],
    ) {
        self.remember_ratios();
        let saved = self
            .history
            .iter()
            .position(|entry| entry.projection.as_ptr() == Arc::as_ptr(projection))
            .map(|index| self.history.remove(index));
        self.prune_history();
        if let Some(saved) = saved {
            // Restoring a panel tab renews the worker generation even when
            // its item snapshot and thumbnail settings are unchanged.
            let restored = Listing {
                generation: listing.generation,
                ..saved.listing
            };
            if restored == listing {
                self.ratios = saved.ratios;
                return;
            }
        }
        self.ratios = items
            .iter()
            .map(|item| {
                if item.is_dir && !item.is_archive() {
                    listing.folder_ratio
                } else {
                    1.0
                }
            })
            .collect();
    }
}
