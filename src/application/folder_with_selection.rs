//! The destination is always a new sibling of the selected entries.
use crate::domain::organizer_conflict::validate_organizer_conflict_name;
use crate::infrastructure::windows::native_menu::selection_has_single_parent;
use std::path::{Path, PathBuf};

pub(crate) fn selection_parent(paths: &[PathBuf]) -> Option<&Path> {
    let parent = paths.first()?.parent()?;
    (parent.is_absolute()
        && paths.iter().all(|path| path.file_name().is_some())
        && selection_has_single_parent(paths))
    .then_some(parent)
}

pub(crate) fn valid_folder_name(name: &str) -> bool {
    name != "~" && !name.trim().is_empty() && validate_organizer_conflict_name(name).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_comes_from_the_selection_even_outside_the_active_panel() {
        let paths = [
            PathBuf::from(r"C:\Folder\file.txt"),
            PathBuf::from(r"c:\folder\subfolder"),
        ];
        assert_eq!(selection_parent(&paths), Some(Path::new(r"C:\Folder")));
        assert_eq!(selection_parent(&paths[..1]), Some(Path::new(r"C:\Folder")));
        assert!(selection_parent(&[r"\\server\share\file.txt".into()]).is_some());
        for paths in [
            vec![],
            vec![r"C:\".into()],
            vec![r"\\server\share".into()],
            vec!["file.txt".into()],
            vec!["::computer::".into()],
            vec![r"C:\Folder\file.txt".into(), r"C:\Other\file.txt".into()],
        ] {
            assert_eq!(selection_parent(&paths), None);
        }
    }

    #[test]
    fn only_a_single_valid_windows_component_is_accepted() {
        for name in [
            "",
            "  ",
            ".",
            "..",
            "~",
            r"..\other",
            "other/name",
            "C:other",
            "a:b",
            "CON.txt",
            "LPT¹",
            "folder.",
            "folder ",
            "a?",
            "a\0b",
            &"😀".repeat(128),
        ] {
            assert!(!valid_folder_name(name), "{name:?}");
        }
        assert!(valid_folder_name("Seleção (1)"));
        assert!(valid_folder_name(&"a".repeat(255)));
    }
}
