use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};
use crate::domain::grid_preferences::ThumbnailLayout;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderLockScope {
    CurrentFolder,
    Descendants,
}

impl FolderLockScope {
    pub fn preference_value(self) -> &'static str {
        match self {
            Self::CurrentFolder => "current_folder",
            Self::Descendants => "descendants",
        }
    }

    pub fn from_preference(value: &str) -> Self {
        match value {
            "descendants" => Self::Descendants,
            _ => Self::CurrentFolder,
        }
    }
}

/// Per-folder view preferences that are "locked" (pinned) by the user.
/// When a folder is locked, navigating to it applies these settings and
/// disables the UI controls so the view cannot be accidentally changed.
#[derive(Debug, Clone)]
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
