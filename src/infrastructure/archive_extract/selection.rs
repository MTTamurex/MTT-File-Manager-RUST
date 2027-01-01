//! Virtual paths from the Shell are relative to the archive root. A basename
//! alone denotes a root entry, never an arbitrary file in another directory.
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    File,
    Folder,
}

#[derive(Default)]
pub(super) struct Selection {
    all: bool,
    paths: HashMap<String, Option<Kind>>,
    longest: usize,
}

fn components(path: &str) -> impl Iterator<Item = &str> {
    path.split(['\\', '/'])
        .filter(|s| !s.is_empty() && *s != ".")
}

impl Selection {
    pub(super) fn all() -> Self {
        Self {
            all: true,
            ..Self::default()
        }
    }

    pub(super) fn is_all(&self) -> bool {
        self.all
    }

    pub(super) fn new(paths: &[&str]) -> Self {
        let mut selection = Self {
            all: false,
            paths: HashMap::with_capacity(paths.len()),
            longest: 0,
        };
        for path in paths {
            let mut name = components(path).collect::<Vec<_>>().join("/");
            name.make_ascii_lowercase();
            selection.longest = selection.longest.max(name.len());
            selection.paths.insert(name, None);
        }
        selection
    }

    pub(super) fn check_matches(&self) -> io::Result<()> {
        if self.paths.values().any(Option::is_none) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Missing archive entry",
            ));
        }
        Ok(())
    }

    pub(super) fn relative(&mut self, entry: &str) -> io::Result<Option<PathBuf>> {
        if components(entry).any(|part| part == "..") {
            if self.all {
                return Err(io::ErrorKind::InvalidData.into());
            }
            return Ok(None);
        }
        let first = if self.all {
            0
        } else if let Some(first) = self.match_start(entry)? {
            first
        } else {
            return Ok(None);
        };
        let mut relative = PathBuf::new();
        for (depth, part) in components(entry).skip(first).enumerate() {
            // Bound the result before allocating it or creating any directories.
            if depth > super::limits::MAX_DIRECTORIES || part.len() > 3 * 255 {
                return Err(super::limit_exceeded());
            }
            relative.push(sanitize(part));
        }
        Ok((!relative.as_os_str().is_empty()).then_some(relative))
    }

    /// Build lookup keys only up to the longest selection. In particular a
    /// GNU long name must not make us hash every prefix of a huge path.
    fn match_start(&mut self, entry: &str) -> io::Result<Option<usize>> {
        let mut parts = components(entry).enumerate().peekable();
        let mut key = String::with_capacity(entry.len().min(self.longest));
        let mut first = None;
        while let Some((index, part)) = parts.next() {
            if !key.is_empty() {
                key.push('/');
            }
            if key.len() + part.len() > self.longest {
                break;
            }
            let start = key.len();
            key.push_str(part);
            key[start..].make_ascii_lowercase();
            if let Some(found) = self.paths.get_mut(&key) {
                let kind = if parts.peek().is_some() {
                    Kind::Folder
                } else {
                    Kind::File
                };
                if found.replace(kind).is_some_and(|previous| previous != kind) {
                    // A path naming both a regular file and a directory is ambiguous.
                    return Err(io::ErrorKind::InvalidData.into());
                }
                if kind == Kind::File || first.is_none() {
                    first = Some(index);
                }
            }
        }
        Ok(first)
    }
}

pub(super) fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        return "_extracted".to_owned();
    }
    let stem = trimmed
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let device = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || device.is_some_and(|n| {
        matches!(
            n,
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        )
    }) {
        return format!("_{trimmed}");
    }
    trimmed.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_full_names_and_selected_folder_boundaries_only() -> io::Result<()> {
        let mut selection = Selection::new(&[r"first\a.txt", "parent/Ü/", "root.txt"]);
        assert_eq!(selection.relative("./First/a.txt")?, Some("a.txt".into()));
        assert_eq!(
            selection.relative("parent/Ü//sub/b.txt")?,
            Some("Ü/sub/b.txt".into())
        );
        assert_eq!(selection.relative("root.txt")?, Some("root.txt".into()));
        for other in [
            "second/a.txt",
            "a.txt",
            "other/root.txt",
            "parent/Ü2/b.txt",
            "parent/Ü/../b.txt",
        ] {
            assert!(selection.relative(other)?.is_none());
        }
        selection.check_matches()
    }

    #[test]
    fn a_deep_unselected_path_is_skipped_but_selected_depth_is_bounded() -> io::Result<()> {
        let mut selection = Selection::new(&["folder"]);
        let path = "a/".repeat(100_000) + "file.txt";
        assert_eq!(selection.relative(&path)?, None);
        let error = selection.relative(&format!("folder/{path}")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        Ok(())
    }

    #[test]
    fn a_file_and_a_folder_at_the_same_selected_path_are_ambiguous() -> io::Result<()> {
        for [first, second] in [["item", "item/child"], ["item/child", "item"]] {
            let mut selection = Selection::new(&["item"]);
            assert!(selection.relative(first)?.is_some());
            assert_eq!(
                selection.relative(second).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
        Ok(())
    }

    #[test]
    fn windows_devices_and_alternate_streams_are_never_output_verbatim() {
        for name in ["CON.txt", "AUX ", "LPT1", "COM².txt", "NUL .txt"] {
            assert!(sanitize(name).starts_with('_'));
        }
        assert_eq!(sanitize("file.txt:stream"), "file.txt_stream");
        assert_eq!(sanitize("..."), "_extracted");
    }
}
