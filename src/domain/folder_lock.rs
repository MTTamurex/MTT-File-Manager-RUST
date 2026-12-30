use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};
use crate::domain::grid_preferences::ThumbnailLayout;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderLockScope {
    CurrentFolder,
    Descendants,
    /// Editable preferences for this folder only, overriding an ancestor's lock.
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
