//! Reuse measured widths on a tab round trip. The projection identifies the
//! exact item order; a filter, sort or replacement listing gets a new one.
use super::{Cache, FileEntry, GroupProjection, Listing};
use std::sync::{Arc, Weak};

// At most 4 MiB of inactive aspect ratios and readiness flags per panel.
const MAX_RATIOS: usize = 4 * 1024 * 1024 / (size_of::<f32>() + size_of::<bool>());

#[derive(Clone)]
pub(super) struct Saved {
    projection: Weak<GroupProjection>,
    listing: Listing,
    ratios: Vec<f32>,
    measured: Vec<bool>,
}

impl Cache {
    fn remember_ratios(&mut self) {
        let Some(listing) = self.listing.take() else {
            return;
        };
        // Leaving before the first paint must not save provisional squares
        // as a measured tab snapshot.
        if self.opening_since.is_some()
            || self.projection.strong_count() == 0
            || listing.count > MAX_RATIOS
        {
            return;
        }
        let saved = Saved {
            projection: std::mem::take(&mut self.projection),
            listing,
            ratios: std::mem::take(&mut self.ratios),
            measured: self.hints.measured(),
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
        opening_time: Option<f64>,
    ) -> Option<Vec<bool>> {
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
                self.opening_since = None;
                return Some(saved.measured);
            }
        }
        self.opening_since = opening_time;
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
        None
    }
}
