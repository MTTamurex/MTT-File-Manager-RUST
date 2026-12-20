//! One directory per address edit. Only the final component changes while typing.
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

mod listing;
mod path;
use listing::ListingKey;
use path::{can_list, last_component, same_folder};
pub(crate) use path::{AddressEdit, EditOrigin};

#[derive(Debug)]
pub(crate) struct Candidate {
    pub name: String,
    pub is_dir: bool,
    folded: String,
}

impl Candidate {
    fn new(name: String, is_dir: bool) -> Self {
        Self {
            folded: fold_prefix(&name),
            is_dir,
            name,
        }
    }
}

fn fold_prefix(text: &str) -> String {
    // A final Greek sigma can become medial as the user extends the prefix.
    let folded = text.to_lowercase();
    if folded.contains('ς') {
        folded.replace('ς', "σ")
    } else {
        folded
    }
}

#[derive(Clone, Copy)]
pub struct SuggestionSource<'a> {
    pub current_items: Option<&'a Arc<Vec<FileEntry>>>,
    pub items_revision: u64,
    pub directory_changes: &'a DirectoryDirtyRegistry,
    pub show_hidden: bool,
}

impl SuggestionSource<'_> {
    fn for_folder(mut self, parent: &Path, current: &str) -> Self {
        self.current_items = self.current_items.filter(|_| same_folder(parent, current));
        self
    }
}

pub(crate) struct CompletedPath {
    pub path: PathBuf,
    pub is_dir: bool,
}

enum RefreshTarget {
    Selected {
        row: usize,
        name: String,
        is_dir: bool,
    },
    Completed(CompletedPath),
}

#[derive(Default)]
pub struct AddressSuggestions {
    parent: PathBuf,
    listing: Arc<ListingKey>,
    input: String,
    // A refresh can invalidate the target without changing the edit history.
    input_origin: EditOrigin,
    // Bytes of the input already resolved by Tab.
    literal_len: usize,
    entries: Vec<Candidate>,
    matches: Vec<usize>,
    pending: Option<mpsc::Receiver<Option<Vec<Candidate>>>>,
    next_listing: Option<ListingKey>,
    read_failed: bool,
    refresh_target: Option<RefreshTarget>,
    pub(crate) selected: Option<usize>,
    pub(crate) completed: Option<CompletedPath>,
    pub(crate) pending_keys: Vec<egui::Key>,
    pub(crate) deferred_input: Vec<egui::Event>,
    pub(crate) popup_pressed: bool,
    pub(crate) reset_scroll: bool,
}

impl AddressSuggestions {
    /// Returns whether the input is a filesystem path that supersedes history.
    pub(crate) fn edit(
        &mut self,
        ctx: &egui::Context,
        input: &str,
        current: &str,
        source: SuggestionSource<'_>,
    ) -> bool {
        self.completed = None;
        self.pending_keys.clear();
        self.refresh_target = None;
        let Some((parent, prefix)) = self.split_path(input, current) else {
            self.reset_for_input(input, current);
            return false;
        };
        let literal_len = self.literal_prefix(input).len();
        self.prepare_listing(ctx, parent, current, source, !prefix.is_empty());
        // A separator can start a new component without changing the parent
        // directory (for example, after a single dot).
        let refining = !self.matches.is_empty() && prefix.starts_with(last_component(&self.input));
        input.clone_into(&mut self.input);
        self.input_origin = EditOrigin::Typed;
        self.literal_len = literal_len;
        self.filter(prefix, refining);
        self.reset_scroll = true;
        true
    }

    /// Revalidate the exact destination before accepting a restored Tab.
    fn restore_completion(
        &mut self,
        ctx: &egui::Context,
        input: &str,
        current: &str,
        source: SuggestionSource<'_>,
    ) {
        let path = Path::new(input.trim_end_matches('\\'));
        let Some(parent) = path.parent().filter(|dir| can_list(dir, current)) else {
            self.reset_for_input(input, input);
            return;
        };
        self.prepare_listing(ctx, parent.to_owned(), current, source, true);
        self.set_completed_input(input);
        self.pending_keys.clear();
        self.matches.clear();
        self.selected = None;
        self.completed = None;
        self.refresh_target = Some(RefreshTarget::Completed(CompletedPath {
            path: path.to_owned(),
            is_dir: input.ends_with('\\'),
        }));
        if self.pending.is_none() {
            self.restore_target("");
        }
    }

    pub(crate) fn tracks_input(&self, input: &str) -> bool {
        self.input == input
    }

    pub(crate) fn dismiss(&mut self) {
        // Keep the editor and any typing that followed Escape in the same pass.
        *self = Self {
            input: std::mem::take(&mut self.input),
            input_origin: self.input_origin,
            literal_len: self.literal_len,
            deferred_input: std::mem::take(&mut self.deferred_input),
            popup_pressed: self.popup_pressed,
            ..Default::default()
        };
    }

    pub(crate) fn poll(
        &mut self,
        ctx: &egui::Context,
        input: &str,
        current: &str,
        source: SuggestionSource<'_>,
    ) -> bool {
        // Navigation or a tab change can replace the text outside TextEdit.
        if !self.tracks_input(input) {
            *self = Self::default();
            self.reset_for_input(input, current);
            return false;
        }
        // Changing panes can leave the text untouched while the open share changes.
        if !self.parent.as_os_str().is_empty() && !can_list(&self.parent, current) {
            self.deferred_input.clear();
            self.dismiss();
            return false;
        }
        if !self.has_active_query() {
            return false;
        }
        let source = source.for_folder(&self.parent, current);
        if self.next_listing.is_some() || !self.listing.is_current(source) {
            self.remember_target();
            self.load(ctx, current, source);
            if self.pending.is_some() {
                return false;
            }
        } else if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Some(entries)) => self.entries = entries,
                Err(mpsc::TryRecvError::Empty) => return false,
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    // Retry on the next edit or source change. Keep observing
                    // the folder without starting a new read on every frame.
                    self.read_failed = true;
                }
            }
            self.pending = None;
        } else {
            return false;
        }
        self.restore_target(last_component(input));
        true
    }

    // The old row is only for comparing the popup position across frames.
    // Always restore the destination by name and type.
    pub(crate) fn selection_before_refresh(&self) -> Option<usize> {
        match self.refresh_target {
            Some(RefreshTarget::Selected { row, .. }) => Some(row),
            _ => self.selected,
        }
    }

    fn remember_target(&mut self) {
        if let Some(row) = self.selected.take() {
            let entry = self.get(row);
            self.refresh_target = Some(RefreshTarget::Selected {
                row,
                name: entry.name.clone(),
                is_dir: entry.is_dir,
            });
        } else if let Some(target) = self.completed.take() {
            self.refresh_target = Some(RefreshTarget::Completed(target));
        }
    }

    fn restore_target(&mut self, prefix: &str) {
        let target = self.refresh_target.take();
        if let Some(RefreshTarget::Completed(completed)) = target {
            // A completed folder ends in a separator, so it has no typed
            // prefix. Revalidate the original entry without reopening the list.
            let name = completed.path.file_name().and_then(|n| n.to_str());
            if self
                .entries
                .iter()
                .any(|entry| entry.is_dir == completed.is_dir && Some(entry.name.as_str()) == name)
            {
                self.completed = Some(completed);
            }
            return;
        }

        self.filter(prefix, false);
        if let Some(RefreshTarget::Selected { name, is_dir, .. }) = target {
            self.selected = (0..self.len()).find(|&row| {
                let entry = self.get(row);
                entry.name == name && entry.is_dir == is_dir
            });
            if self.selected.is_none() {
                // Queued navigation started at this row. Replaying it
                // from the top could complete an unrelated destination.
                self.pending_keys.clear();
            }
        }
    }

    fn filter(&mut self, prefix: &str, refining: bool) {
        self.selected = None;
        if prefix.is_empty() {
            self.matches.clear();
            return;
        }
        let prefix = fold_prefix(prefix);
        if refining {
            self.matches
                .retain(|&i| self.entries[i].folded.starts_with(&prefix));
            return;
        }
        self.matches.clear();
        self.matches.extend(
            self.entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.folded.starts_with(&prefix))
                .map(|(index, _)| index),
        );
    }

    pub(crate) fn len(&self) -> usize {
        self.matches.len()
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.pending.is_some() && self.has_active_query()
    }

    pub(crate) fn is_suggesting(&self) -> bool {
        !self.matches.is_empty() || self.is_loading()
    }

    pub(crate) fn awaiting_target(&self) -> bool {
        self.is_loading() && (self.refresh_target.is_some() || !self.pending_keys.is_empty())
    }

    /// A pane switch can invalidate a choice without loading a new listing.
    /// A different address supplied by navigation has no prior choice.
    pub(crate) fn has_choice_for(&self, input: &str) -> bool {
        self.input == input
            && (self.selected.is_some() || self.completed.is_some() || self.awaiting_target())
    }

    fn has_active_query(&self) -> bool {
        !self.parent.as_os_str().is_empty()
            && (!self.input.ends_with(['\\', '/'])
                || self.completed.is_some()
                || self.refresh_target.is_some())
    }

    pub(crate) fn get(&self, row: usize) -> &Candidate {
        &self.entries[self.matches[row]]
    }

    pub(crate) fn path(&self, row: usize) -> PathBuf {
        self.parent.join(&self.get(row).name)
    }

    fn set_completed_input(&mut self, input: &str) {
        input.clone_into(&mut self.input);
        self.input_origin = EditOrigin::Completion;
        self.literal_len = if input.contains('%') { input.len() } else { 0 };
    }

    pub(crate) fn complete(&mut self, input: &mut String) {
        let row = self.selected.unwrap_or(0);
        let path = self.path(row);
        let is_dir = self.get(row).is_dir;
        *input = path.to_string_lossy().into_owned();
        if is_dir {
            input.push('\\');
        }
        self.completed = Some(CompletedPath { path, is_dir });
        self.set_completed_input(input);
        self.selected = None;
        self.matches.clear();
    }

    pub(crate) fn move_selection(&mut self, up: bool) {
        let count = self.len();
        if count > 0 {
            self.selected = Some(match (self.selected, up) {
                (None, true) | (Some(0), true) => count - 1,
                (Some(index), true) => index - 1,
                (None, false) => 0,
                (Some(index), false) => (index + 1) % count,
            });
        }
    }
}

#[cfg(test)]
mod tests;
