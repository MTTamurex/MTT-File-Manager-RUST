//! Read the next rows ahead of scrolling without queueing the whole listing.
use super::{FileVersion, Hints, State};
use crate::app::column_state::DimensionCache;
use crate::domain::file_entry::{is_path_inside_archive, FileEntry, SyncStatus};
use crate::infrastructure::{io_priority::IOPriority, windows::metadata::dimensions};
use crate::ui::preview_panel::ts_preview::{self, Status};
use crate::workers::thumbnail::extraction::orientation::read_exif_orientation;
use eframe::egui;
use image::metadata::Orientation;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

// Keep a few files queued per reader. A jump drops the old queue, and a
// stalled Windows handler cannot hold back the other readers' results.
const MAX_READS: usize = 16;

#[derive(Clone)]
pub(super) struct Read {
    path: PathBuf,
    version: FileVersion,
    epoch: u64,
    pub(super) result: Arc<OnceLock<Option<[u32; 2]>>>,
}

fn thumbnail_size(path: &Path, [w, h]: [u32; 2]) -> [u32; 2] {
    // Columns describe encoded pixels. Gallery follows the rotation applied
    // by the JPEG/TIFF thumbnail worker, including mirrored quarter turns.
    match read_exif_orientation(path, IOPriority::Interactive) {
        Some(
            Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH,
        ) => [h, w],
        _ => [w, h],
    }
}

impl Hints {
    pub(super) fn receive_originals(
        &mut self,
        items: &[FileEntry],
        epochs: &HashMap<PathBuf, u64>,
    ) {
        self.originals.retain(|&index, read| {
            let item = &items[index];
            if !matches!(self.states[index], State::Missing)
                || item.path != read.path
                || FileVersion::from(item) != read.version
                || epochs.get(&item.path).copied().unwrap_or_default() != read.epoch
            {
                return false;
            }
            let Some(size) = read.result.get() else {
                return true;
            };
            self.states[index] = if let Some([w, h]) = size {
                let ratio = *w as f32 / *h as f32;
                self.recent
                    .put(read.path.clone(), (read.version, read.epoch, ratio));
                State::Ready(ratio)
            } else {
                State::AwaitingThumbnail
            };
            false
        });
    }

    pub(in super::super) fn observe_visible(
        &mut self,
        ctx: &egui::Context,
        item: &FileEntry,
        index: usize,
    ) {
        if matches!(self.states[index], State::Unseen)
            && matches!(
                ts_preview::observe(ctx, item),
                Some(Status::Text | Status::Unavailable)
            )
        {
            self.states[index] = State::Done;
        }
    }

    pub(in super::super) fn request_originals(
        &mut self,
        ctx: &egui::Context,
        dimensions: &DimensionCache,
        items: &[FileEntry],
        epochs: &HashMap<PathBuf, u64>,
        indices: impl Iterator<Item = usize>,
    ) {
        let mut wanted = [usize::MAX; MAX_READS];
        let mut count = 0;
        for index in indices {
            let item = &items[index];
            if !matches!(self.states[index], State::Missing) {
                continue;
            }
            if item.is_recycle_item()
                || item.sync_status == SyncStatus::CloudOnly
                || !dimensions::may_have_dimensions(&item.path)
                || is_path_inside_archive(&item.path)
            {
                self.states[index] = State::Done;
                continue;
            }
            wanted[count] = index;
            count += 1;
            if count == MAX_READS {
                break;
            }
        }
        let wanted = &wanted[..count];
        self.originals.retain(|index, _| wanted.contains(index));
        if self.originals.len() == count {
            return;
        }
        let Some(pool) = dimensions::readers() else {
            for &index in wanted {
                self.states[index] = State::AwaitingThumbnail;
            }
            return;
        };
        for &index in wanted {
            self.originals.entry(index).or_insert_with(|| {
                let item = &items[index];
                let read = Read {
                    path: item.path.clone(),
                    version: item.into(),
                    epoch: epochs.get(&item.path).copied().unwrap_or_default(),
                    result: Arc::default(),
                };
                let pending = Arc::downgrade(&read.result);
                let path = read.path.clone();
                let probe = dimensions.gallery_reader(item);
                let ctx = ctx.clone();
                pool.spawn_fifo(move || {
                    if pending.strong_count() == 0 {
                        return;
                    }
                    let size = catch_unwind(AssertUnwindSafe(|| {
                        probe().map(|size| thumbnail_size(&path, size))
                    }))
                    .unwrap_or_default();
                    if let Some(result) = pending.upgrade() {
                        let _ = result.set(size);
                        ctx.request_repaint();
                    }
                });
                read
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blocked_read_does_not_delay_a_neighbor_or_overwrite_a_newer_version() {
        let mut items = ["a.mp4", "b.mp4", "c.mp4", "d.mp4", "e.mp4"]
            .map(|name| FileEntry::from_path(name.into(), false));
        let mut hints = Hints::new(items.len());
        for (index, item) in items.iter().enumerate() {
            hints.states[index] = State::Missing;
            let read = Read {
                path: item.path.clone(),
                version: item.into(),
                epoch: 0,
                result: Arc::default(),
            };
            if index != 0 {
                read.result.set(Some([1920, 1080])).unwrap();
            }
            hints.originals.insert(index, read);
        }
        let blocked = Arc::downgrade(&hints.originals[&0].result);
        items[2].size += 1;
        let epochs = HashMap::from([(items[3].path.clone(), 1)]);
        assert_eq!(hints.resolve(4, Some(0.75)), Some(0.75));
        hints.receive(&items, &epochs);
        assert_eq!(hints.originals.len(), 1);
        assert!(hints.needs_early_thumbnail(0));
        assert!((1..items.len()).all(|i| !hints.needs_early_thumbnail(i)));
        assert_eq!(hints.resolve(1, None), Some(16.0 / 9.0));
        for index in [0, 2, 3, 4] {
            assert_eq!(hints.resolve(index, None), None);
        }
        // A jump leaves no readers queued for files outside the new window.
        hints.request_originals(
            &egui::Context::default(),
            &DimensionCache::default(),
            &items,
            &epochs,
            4..5,
        );
        assert!(blocked.upgrade().is_none());
    }
}
