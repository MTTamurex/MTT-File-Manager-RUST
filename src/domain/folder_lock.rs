use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};
use crate::domain::grid_preferences::ThumbnailLayout;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderLockScope {
    CurrentFolder,
    Descendants,
    /// Editable preferences for this folder only.
    Editable,
}

impl FolderLockScope {
    pub fn is_locked(self) -> bool {
        self != Self::Editable
    }

    pub fn preference_value(self) -> &'static str {
        match self {
            Self::CurrentFolder => "current_folder",
            Self::Descendants => "descendants",
            Self::Editable => "editable",
        }
    }

    pub fn from_preference(value: &str) -> Self {
        match value {
            "descendants" => Self::Descendants,
            "editable" => Self::Editable,
            _ => Self::CurrentFolder,
        }
    }
}

/// Saved folder view. Its scope determines inheritance and whether edits are allowed.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderLock {
    pub view_mode: ViewMode,
    /// Older locks have no saved layout and follow the appearance preference.
    pub grid_layout: Option<ThumbnailLayout>,
    pub sort_mode: SortMode,
    pub sort_descending: bool,
    pub folders_position: FoldersPosition,
    pub group_mode: GroupMode,
    pub group_descending: bool,
    pub scope: FolderLockScope,
}

#[derive(Debug, Default, PartialEq)]
pub struct FolderLocks {
    pub local: HashMap<String, FolderLock>,
    /// Only needed once a tree's root and its subfolders have different views.
    pub subfolders: HashMap<String, FolderLock>,
}

/// How a write to the current folder affects the view inherited by its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubfolderChange {
    Keep,
    Separate,
    Clear,
}

impl FolderLocks {
    pub fn for_subfolders(&self, path: &str) -> Option<(&str, &FolderLock)> {
        self.local
            .get_key_value(path)
            .filter(|(_, view)| view.scope == FolderLockScope::Descendants)
            .or_else(|| self.subfolders.get_key_value(path))
            .map(|(source, view)| (source.as_str(), view))
    }

    pub fn len(&self) -> usize {
        self.local.len() + self.subfolders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.local.is_empty() && self.subfolders.is_empty()
    }
}

#[cfg(test)]
impl<const N: usize> From<[(String, FolderLock); N]> for FolderLocks {
    fn from(entries: [(String, FolderLock); N]) -> Self {
        Self {
            local: entries.into(),
            ..Default::default()
        }
    }
}
