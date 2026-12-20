use super::{same_folder, AddressSuggestions, Candidate, FileEntry, SuggestionSource};
use crate::infrastructure::directory_dirty_registry::DirectoryObservation;
use crate::infrastructure::onedrive;
use crate::infrastructure::windows::directory_entry_filter::should_include_directory_entry;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Weak};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

const SYNC_ITEM_LIMIT: usize = 1024;

#[derive(Default)]
pub(super) struct ListingKey {
    snapshot: Weak<Vec<FileEntry>>,
    items_revision: Option<u64>,
    observation: Option<Arc<DirectoryObservation>>,
    from_disk: bool,
    show_hidden: bool,
}

impl ListingKey {
    pub(super) fn new(parent: &Path, source: SuggestionSource<'_>) -> Self {
        let observation = source.directory_changes.observe(parent);
        Self {
            snapshot: source.current_items.map(Arc::downgrade).unwrap_or_default(),
            items_revision: source.current_items.map(|_| source.items_revision),
            from_disk: source.current_items.is_none() || observation.was_dirty(),
            observation: Some(observation),
            show_hidden: source.show_hidden,
        }
    }

    fn same_snapshot(&self, source: SuggestionSource<'_>) -> bool {
        // Revisions are local to each pane. Keep only a weak reference to
        // distinguish panes with equal revisions after a switch.
        match source.current_items {
            Some(items) => {
                self.items_revision == Some(source.items_revision)
                    && self.snapshot.as_ptr() == Arc::as_ptr(items)
            }
            None => self.items_revision.is_none(),
        }
    }

    fn changed(&self) -> bool {
        self.observation.as_ref().is_none_or(|read| read.changed())
    }

    pub(super) fn is_current(&self, source: SuggestionSource<'_>) -> bool {
        self.show_hidden == source.show_hidden && self.same_snapshot(source) && !self.changed()
    }

    fn stale_snapshot(&self, source: SuggestionSource<'_>) -> bool {
        self.same_snapshot(source) && (self.from_disk || self.changed())
    }
}

// The panel marks archives as navigable. A zero-sized entry with an archive
// extension can also be a real directory, so its attributes need checking.
fn snapshot_is_dir(item: &FileEntry) -> Option<bool> {
    if item.is_dir && item.is_archive() {
        (item.size > 0).then_some(false)
    } else {
        Some(item.is_dir)
    }
}

impl AddressSuggestions {
    pub(super) fn prepare_listing(
        &mut self,
        ctx: &egui::Context,
        parent: PathBuf,
        current: &str,
        source: SuggestionSource<'_>,
        need_entries: bool,
    ) {
        let source = source.for_folder(&parent, current);
        if self.parent == parent
            && !self.read_failed
            && self.next_listing.is_none()
            && self.listing.is_current(source)
        {
            return;
        }
        // Keep Tab in the editor without enumerating an unfiltered folder.
        if !need_entries {
            *self = Self::default();
            return;
        }
        if self.parent != parent {
            *self = Self {
                parent,
                ..Default::default()
            };
        }
        self.load(ctx, current, source);
    }

    pub(super) fn load(
        &mut self,
        ctx: &egui::Context,
        current: &str,
        source: SuggestionSource<'_>,
    ) {
        // The watcher uses the panel's spelling, even if the typed path differs in case.
        let observed = if source.current_items.is_some() {
            Path::new(current)
        } else {
            &self.parent
        };
        let key = match self.next_listing.take() {
            Some(next) if next.is_current(source) => next,
            previous => {
                // Keep the disk fallback for a stale panel even if another
                // reader acknowledges the change while the first job runs.
                let mut key = ListingKey::new(observed, source);
                key.from_disk |= self.listing.stale_snapshot(source)
                    || previous.is_some_and(|next| next.stale_snapshot(source));
                key
            }
        };
        let show_hidden = source.show_hidden;
        let inline = source.current_items.filter(|items| {
            !key.from_disk
                && items.len() <= SYNC_ITEM_LIMIT
                && items
                    .iter()
                    .filter(|item| show_hidden || !item.is_hidden)
                    .all(|item| snapshot_is_dir(item).is_some())
        });
        // Coalesce changes while a read or sort of this folder is running.
        // Switching sources or getting an in-memory result can proceed immediately.
        if self.listing.from_disk == key.from_disk
            && inline.is_none()
            && self
                .pending
                .as_ref()
                .is_some_and(|rx| matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)))
        {
            self.next_listing = Some(key);
            return;
        }

        self.pending = None;
        self.read_failed = false;
        self.selected = None;
        self.entries.clear();
        self.matches.clear();
        self.listing = Arc::new(key);
        if let Some(items) = inline {
            self.entries = snapshot_candidates(&self.parent, items, show_hidden);
            return;
        }

        let (tx, rx) = mpsc::channel();
        // A queued job must neither pin the panel nor start a directory read
        // after the edit has been dismissed or moved to another folder.
        let listing = Arc::downgrade(&self.listing);
        let parent = self.parent.clone();
        let ctx = ctx.clone();
        self.pending = Some(rx);
        rayon::spawn(move || {
            let Some(listing) = listing.upgrade() else {
                return;
            };
            let entries = if listing.from_disk {
                disk_candidates(&parent, show_hidden)
            } else {
                listing
                    .snapshot
                    .upgrade()
                    .map(|items| snapshot_candidates(&parent, &items, show_hidden))
            };
            if tx.send(entries).is_ok() {
                ctx.request_repaint();
            }
        });
    }
}

pub(super) fn snapshot_candidates(
    parent: &Path,
    items: &[FileEntry],
    show_hidden: bool,
) -> Vec<Candidate> {
    sorted(
        items
            .iter()
            .filter(|item| show_hidden || !item.is_hidden)
            // Completions join the name to the typed folder. Reject stale
            // entries and display labels that would produce another path.
            .filter(|item| {
                item.path
                    .file_name()
                    .is_some_and(|name| name == item.name.as_str())
                    && !item.name.contains([':', '\0'])
                    && item
                        .path
                        .parent()
                        .is_some_and(|dir| same_folder(parent, dir))
            })
            .map(|item| {
                let is_dir =
                    snapshot_is_dir(item).unwrap_or_else(|| onedrive::fast_is_dir(&item.path));
                Candidate::new(item.name.clone(), is_dir)
            }),
    )
}

pub(super) fn disk_candidates(parent: &Path, show_hidden: bool) -> Option<Vec<Candidate>> {
    // This helper uses a single Win32 enumeration pass, with a timeout on cloud roots.
    let onedrive::IoTimeoutResult::Ok(items) = onedrive::onedrive_read_directory(parent) else {
        return None;
    };
    Some(sorted(
        items
            .into_iter()
            .filter(|(name, attributes, ..)| {
                should_include_directory_entry(name, *attributes, show_hidden)
            })
            .map(|(name, attributes, ..)| {
                Candidate::new(name, attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0)
            }),
    ))
}

fn sorted(entries: impl Iterator<Item = Candidate>) -> Vec<Candidate> {
    let mut entries: Vec<_> = entries.collect();
    entries.sort_unstable_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| natord::compare(&a.folded, &b.folded))
    });
    entries
}

#[cfg(test)]
mod tests;
