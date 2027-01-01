use crate::domain::file_entry::{ends_with_ignore_case, ARCHIVE_EXTENSIONS};
use crate::domain::organizer_conflict::validate_organizer_conflict_name;
use std::path::{Component, Path, PathBuf, Prefix};

pub(crate) fn suggested_destination(archive: &Path) -> Option<PathBuf> {
    let name = archive.file_name()?.to_str()?;
    let extension = ARCHIVE_EXTENSIONS
        .iter()
        .find(|extension| ends_with_ignore_case(name, extension))?;
    let stem = super::selection::sanitize(&name[..name.len() - extension.len()]);
    Some(archive.with_file_name(stem))
}

/// Lexical only: the editor must never probe a network path as it is typed.
pub(crate) fn valid_destination(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    path.components().all(|component| match component {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => true,
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                !server.is_empty()
                    && !share.is_empty()
                    && server != "."
                    && server != ".."
                    && share != "."
                    && share != ".."
            }
            _ => false,
        },
        Component::RootDir => true,
        Component::Normal(name) => name
            .to_str()
            .is_some_and(|name| validate_organizer_conflict_name(name).is_ok()),
        Component::CurDir | Component::ParentDir => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_a_safe_sibling_without_the_entire_archive_suffix() {
        for (name, expected) in [
            ("file.v1.ZIP", "file.v1"),
            ("file.Tar.Gz", "file"),
            ("file.tar.zst", "file"),
            ("file.tgz", "file"),
            ("file.7z", "file"),
            (".zip", "_extracted"),
            ("...zip", "_extracted"),
        ] {
            let parent = Path::new(r"C:\Folder");
            assert_eq!(
                suggested_destination(&parent.join(name)),
                Some(parent.join(expected))
            );
        }
    }

    #[test]
    fn accepts_drive_and_share_paths_but_rejects_relative_and_device_names() {
        for path in [
            r"C:\",
            r"Z:\Folder",
            r"\\server\share\folder",
            r"\\?\C:\Folder",
        ] {
            assert!(valid_destination(Path::new(path)), "{path}");
        }
        for path in [
            "",
            "folder",
            r"C:folder",
            r"\\server",
            r"C:\..\folder",
            r"C:\file:stream",
            r"C:\NUL",
            r"\\.\pipe\name",
            r"\\?\GLOBALROOT\Device",
            r"C:\bad?",
        ] {
            assert!(!valid_destination(Path::new(path)), "{path}");
        }
    }
}
