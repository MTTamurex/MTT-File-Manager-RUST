//! One directory per address edit. Only the final component changes while typing.
use crate::domain::file_entry::{is_archive_extension, FileEntry};
use crate::infrastructure::onedrive;
use crate::infrastructure::windows::{
    directory_entry_filter::should_include_directory_entry, environment::expand_environment_strings,
};
use eframe::egui;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{mpsc, Arc};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

#[derive(Debug)]
pub(crate) struct Candidate {
    pub name: String,
    pub is_dir: bool,
    folded: String,
}

impl Candidate {
    fn new(name: String, is_dir: bool) -> Self {
        Self {
            folded: name.to_lowercase(),
            is_dir: is_dir || is_archive_extension(&name),
            name,
        }
    }
}

#[derive(Default)]
pub struct AddressSuggestions {
    parent: PathBuf,
    input: String,
    entries: Vec<Candidate>,
    matches: Vec<usize>,
    pending: Option<mpsc::Receiver<Vec<Candidate>>>,
    pub(crate) selected: Option<usize>,
    pub(crate) completed_file: Option<PathBuf>,
}

impl AddressSuggestions {
    /// Returns whether the input is a filesystem path that supersedes history.
    pub(crate) fn edit(
        &mut self,
        ctx: &egui::Context,
        input: &str,
        current: &str,
        current_items: Option<&Arc<Vec<FileEntry>>>,
        show_hidden: bool,
    ) -> bool {
        self.completed_file = None;
        let Some((parent, prefix)) = split_path(input, current) else {
            *self = Self::default();
            return false;
        };
        if self.parent != parent {
            // Dropping the previous receiver also discards late results.
            *self = Self::default();
            if prefix.is_empty() {
                return true;
            }
            self.parent = parent;
            let items = current_items.filter(|_| same_folder(&self.parent, current));
            self.load(ctx, items, show_hidden);
        }
        let refining = !self.matches.is_empty() && input.starts_with(&self.input);
        input.clone_into(&mut self.input);
        self.filter(prefix, refining);
        true
    }

    fn load(
        &mut self,
        ctx: &egui::Context,
        items: Option<&Arc<Vec<FileEntry>>>,
        show_hidden: bool,
    ) {
        // Keep small, already loaded folders responsive even on the first keystroke.
        if let Some(items) = items.filter(|items| items.len() <= 1024) {
            self.entries = candidates(Some(items), &self.parent, show_hidden);
            return;
        }

        let (tx, rx) = mpsc::channel();
        let items = items.cloned();
        let parent = self.parent.clone();
        let ctx = ctx.clone();
        self.pending = Some(rx);
        rayon::spawn(move || {
            let entries = candidates(items.as_deref().map(Vec::as_slice), &parent, show_hidden);
            if tx.send(entries).is_ok() {
                ctx.request_repaint();
            }
        });
    }

    pub(crate) fn poll(&mut self, input: &str) -> bool {
        // Navigation or a tab change can replace the text outside TextEdit.
        if !self.input.is_empty() && self.input != input {
            *self = Self::default();
            return false;
        }
        let Some(rx) = &self.pending else {
            return false;
        };
        match rx.try_recv() {
            Ok(entries) => self.entries = entries,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => {}
        }
        self.pending = None;
        let prefix = input.rsplit(['\\', '/']).next().unwrap_or_default();
        self.filter(prefix, false);
        true
    }

    fn filter(&mut self, prefix: &str, refining: bool) {
        self.selected = None;
        if prefix.is_empty() {
            self.matches.clear();
            return;
        }
        let prefix = prefix.to_lowercase();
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

    pub(crate) fn get(&self, row: usize) -> &Candidate {
        &self.entries[self.matches[row]]
    }

    pub(crate) fn path(&self, row: usize) -> PathBuf {
        self.parent.join(&self.get(row).name)
    }

    pub(crate) fn complete(&mut self, input: &mut String) {
        let row = self.selected.unwrap_or(0);
        let path = self.path(row);
        *input = path.to_string_lossy().into_owned();
        if self.get(row).is_dir {
            input.push('\\');
        } else {
            // Enter after Tab should open this file, never navigate into it.
            self.completed_file = Some(path);
        }
        self.input.clone_from(input);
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

fn same_folder(parent: &Path, current: &str) -> bool {
    parent == Path::new(current)
        || parent
            .to_string_lossy()
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(current.trim_end_matches('\\'))
}

fn split_path<'a>(input: &'a str, current: &str) -> Option<(PathBuf, &'a str)> {
    let (base, prefix) = input.split_at(input.rfind(['\\', '/'])? + 1);
    let base = expand_environment_strings(base).replace('/', "\\");
    let parent = PathBuf::from(base);
    if !parent.is_absolute() || input.contains(['\0', '*', '?', '"', '<', '>', '|']) {
        return None;
    }
    let Component::Prefix(p) = parent.components().next()? else {
        return None;
    };
    match p.kind() {
        Prefix::Disk(_) => {}
        // Typing or pasting a path must not connect to a new network share.
        Prefix::UNC(_, share)
            if !share.is_empty() && Path::new(current).starts_with(p.as_os_str()) => {}
        _ => return None,
    }
    Some((parent, prefix))
}

fn candidates(items: Option<&[FileEntry]>, parent: &Path, show_hidden: bool) -> Vec<Candidate> {
    let mut entries: Vec<_> = if let Some(items) = items {
        items
            .iter()
            .filter(|item| show_hidden || !item.is_hidden)
            .map(|item| Candidate::new(item.name.clone(), item.is_dir))
            .collect()
    } else {
        // This helper uses a single Win32 enumeration pass, with a timeout on cloud roots.
        let onedrive::IoTimeoutResult::Ok(items) = onedrive::onedrive_read_directory(parent) else {
            return Vec::new();
        };
        items
            .into_iter()
            .filter(|(name, attributes, ..)| {
                should_include_directory_entry(name, *attributes, show_hidden)
            })
            .map(|(name, attributes, ..)| {
                Candidate::new(name, attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0)
            })
            .collect()
    };
    entries.sort_unstable_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| natord::compare(&a.folded, &b.folded))
    });
    entries
}

#[cfg(test)]
mod tests;
