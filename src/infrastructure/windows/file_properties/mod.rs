//! Data for MTT's own Properties window. Every function here may block on disk
//! or COM and is called only from the window's background threads.
pub mod attributes;
pub mod details;
pub mod drive;
pub mod general;
pub mod hashes;
pub mod rating;
pub mod security;
pub mod signature;
mod wide;

use crate::domain::file_entry::is_path_inside_existing_archive_file;
use crate::domain::special_paths::is_virtual_path;
use std::path::{Component, Path, PathBuf};

/// What a Properties window shows. Anything else stays with the Windows sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropertiesTarget {
    File(PathBuf),
    Folder(PathBuf),
    Drive(PathBuf),
    Multi(Vec<PathBuf>),
}

impl PropertiesTarget {
    /// Classifies a selection. `None` means the Windows Properties sheet must be used.
    pub fn classify(paths: &[PathBuf]) -> Option<Self> {
        if paths.is_empty() || !paths.iter().all(|path| is_supported(path)) {
            return None;
        }
        if let [path] = paths {
            if super::is_drive_root_path(path) {
                return Some(Self::Drive(path.clone()));
            }
            let metadata = std::fs::symlink_metadata(path).ok()?;
            return Some(if general::is_directory(&metadata) {
                Self::Folder(path.clone())
            } else {
                Self::File(path.clone())
            });
        }
        // Several drives together keep the native combined sheet.
        if paths.iter().any(|path| super::is_drive_root_path(path)) {
            return None;
        }
        if !paths
            .iter()
            .all(|path| std::fs::symlink_metadata(path).is_ok())
        {
            return None;
        }
        let mut sorted = paths.to_vec();
        sorted.sort();
        sorted.dedup();
        Some(if sorted.len() == 1 {
            Self::classify(&sorted)?
        } else {
            Self::Multi(sorted)
        })
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        match self {
            Self::File(path) | Self::Folder(path) | Self::Drive(path) => vec![path.clone()],
            Self::Multi(paths) => paths.clone(),
        }
    }

    /// Identity of the window: the same selection focuses the open window.
    pub fn key(&self) -> Vec<PathBuf> {
        let mut paths = self.paths();
        for path in &mut paths {
            *path = PathBuf::from(path.to_string_lossy().to_lowercase());
        }
        paths.sort();
        paths
    }
}

fn is_supported(path: &Path) -> bool {
    let text = path.to_string_lossy();
    path.is_absolute()
        && !is_virtual_path(&text)
        && !text.starts_with("::")
        && !is_path_inside_existing_archive_file(path)
        && !path.components().any(|component| {
            matches!(component, Component::Normal(name)
                if name.to_string_lossy().eq_ignore_ascii_case("$Recycle.Bin"))
        })
}

#[cfg(test)]
mod tests;
