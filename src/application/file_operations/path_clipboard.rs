//! Text-only path copying; distinct from file copy/cut clipboard payloads.
use super::{sanitize_operation_path, OpResult};
use clipboard_win::{formats, Setter};
use std::path::{Path, PathBuf};

fn write_text(text: &str) -> OpResult<()> {
    if let Ok(_clipboard) = crate::infrastructure::windows_clipboard::open::open(10) {
        if formats::Unicode.write_clipboard(&text).is_ok() {
            return Ok(());
        }
    }
    Err(rust_i18n::t!("operations.error_clipboard").to_string())
}

/// Retains the unquoted single-path API used by existing callers and file-copy fallbacks.
pub fn copy_path_to_clipboard(path: &Path) -> OpResult<()> {
    let path = sanitize_operation_path(path)?;
    write_text(&path.to_string_lossy())
}

/// How "Copy path" writes each path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathTextFormat {
    pub quotes: bool,
    pub forward_slashes: bool,
}

impl Default for PathTextFormat {
    /// File Explorer's format.
    fn default() -> Self {
        Self {
            quotes: true,
            forward_slashes: false,
        }
    }
}

fn paths_text(paths: &[PathBuf], format: PathTextFormat) -> String {
    paths
        .iter()
        .map(|path| {
            let mut text = path.to_string_lossy().into_owned();
            if format.forward_slashes {
                text = text.replace('\\', "/");
            }
            if format.quotes {
                text = format!("\"{text}\"");
            }
            text
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

#[cfg(test)]
fn quoted_paths_text(paths: &[PathBuf]) -> String {
    paths_text(paths, PathTextFormat::default())
}

fn prepare_paths_text(paths: &[PathBuf], format: PathTextFormat) -> OpResult<String> {
    let validated = paths
        .iter()
        .map(|path| sanitize_operation_path(path))
        .collect::<OpResult<Vec<_>>>()?;
    Ok(paths_text(&validated, format))
}

/// Copy path: one path per Windows text line, quoted by default like File
/// Explorer.
pub fn copy_paths_as_text_to_clipboard(paths: &[PathBuf], format: PathTextFormat) -> OpResult<()> {
    if paths.is_empty() {
        return Ok(());
    }
    // Validate the entire selection before opening (and potentially replacing) the clipboard.
    let text = prepare_paths_text(paths, format)?;
    write_text(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_path_text_includes_all_origins_in_selection_order() {
        let paths = [
            PathBuf::from(r"C:\Folder\file.txt"),
            PathBuf::from(r"D:\Other\file.txt"),
        ];
        assert_eq!(
            quoted_paths_text(&paths),
            "\"C:\\Folder\\file.txt\"\r\n\"D:\\Other\\file.txt\""
        );
    }

    #[test]
    fn copy_path_text_quotes_single_items_and_preserves_spaces_unicode_and_unc() {
        for path in [
            r"C:\Folder Name\arquivo ação.txt",
            r"\\server\share\Folder Name\file.txt",
        ] {
            assert_eq!(
                quoted_paths_text(&[PathBuf::from(path)]),
                format!("\"{path}\"")
            );
        }
    }

    #[test]
    fn copy_path_text_validates_the_whole_selection_before_writing() {
        let folder = tempfile::tempdir().unwrap();
        let paths = [folder.path().to_path_buf(), PathBuf::from("invalid\0.txt")];
        assert!(prepare_paths_text(&paths, PathTextFormat::default()).is_err());
    }

    #[test]
    fn empty_path_copy_does_not_access_or_replace_the_clipboard() {
        assert_eq!(quoted_paths_text(&[]), "");
        assert!(copy_paths_as_text_to_clipboard(&[], PathTextFormat::default()).is_ok());
    }

    #[test]
    fn copy_path_text_can_drop_quotes_and_use_forward_slashes() {
        let paths = [PathBuf::from(r"C:\Folder Name\file.txt")];
        let plain = PathTextFormat {
            quotes: false,
            forward_slashes: false,
        };
        assert_eq!(paths_text(&paths, plain), r"C:\Folder Name\file.txt");
        let posix = PathTextFormat {
            quotes: false,
            forward_slashes: true,
        };
        assert_eq!(paths_text(&paths, posix), "C:/Folder Name/file.txt");
        let quoted_posix = PathTextFormat {
            quotes: true,
            forward_slashes: true,
        };
        assert_eq!(
            paths_text(&paths, quoted_posix),
            "\"C:/Folder Name/file.txt\""
        );
    }
}
