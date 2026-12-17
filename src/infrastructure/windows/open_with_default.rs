//! Keeps the effective default application in the "Open with" list.
//!
//! Windows' recommended handlers omit an app chosen through "Always open
//! with" when it only exists as `Applications\<exe>` (no ProgID of its own for
//! the extension), even though double-clicking the file launches it.

use std::path::{Path, PathBuf};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::UI::Shell::{
    AssocQueryStringW, ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_EXECUTABLE,
};

/// The executable that opens `extension` (NUL-terminated, e.g. ".7z").
pub fn default_executable(extension_wide: &[u16]) -> Option<PathBuf> {
    let verb: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
    let query = |buffer: Option<PWSTR>, length: &mut u32| {
        // SAFETY: NUL-terminated inputs; `length` is the buffer size in
        // characters, or receives the size needed when `buffer` is `None`.
        unsafe {
            AssocQueryStringW(
                ASSOCF_INIT_IGNOREUNKNOWN,
                ASSOCSTR_EXECUTABLE,
                PCWSTR(extension_wide.as_ptr()),
                PCWSTR(verb.as_ptr()),
                buffer,
                length,
            )
        }
    };
    let mut length = 0u32;
    let _ = query(None, &mut length);
    if length <= 1 {
        return None;
    }
    let mut text = vec![0u16; length as usize];
    query(Some(PWSTR(text.as_mut_ptr())), &mut length)
        .ok()
        .ok()?;
    let end = text
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(text.len());
    let path = String::from_utf16_lossy(&text[..end]);
    (!path.trim().is_empty()).then(|| PathBuf::from(path))
}

pub fn same_executable(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| path.to_string_lossy().trim_matches('"').to_lowercase();
    normalize(left) == normalize(right)
}

/// Puts the default handler first when the recommended list lacks it.
/// `find_in_all` is only called when it is missing.
pub fn with_default_first<T>(
    mut recommended: Vec<T>,
    is_default: impl Fn(&T) -> bool,
    find_in_all: impl FnOnce() -> Option<T>,
) -> Vec<T> {
    if !recommended.iter().any(is_default) {
        if let Some(handler) = find_in_all() {
            recommended.insert(0, handler);
        }
    }
    recommended
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merge(recommended: &[&str], default: &str, all: &[&str]) -> Vec<String> {
        let recommended = recommended.iter().map(|name| name.to_string()).collect();
        let is_default = |name: &String| same_executable(Path::new(name), Path::new(default));
        with_default_first(recommended, is_default, || {
            all.iter()
                .map(|name| name.to_string())
                .find(|name| is_default(name))
        })
    }

    #[test]
    fn missing_default_is_moved_to_the_top() {
        assert_eq!(
            merge(
                &[r"C:\Apps\viewer.exe", r"C:\Apps\player.exe"],
                r"C:\Apps\Archiver.exe",
                &[r"C:\Apps\player.exe", r"C:\Apps\archiver.exe"],
            ),
            [
                r"C:\Apps\archiver.exe",
                r"C:\Apps\viewer.exe",
                r"C:\Apps\player.exe"
            ]
        );
    }

    #[test]
    fn present_default_is_not_duplicated() {
        assert_eq!(
            merge(
                &[r"C:\Apps\viewer.exe", r"C:\Apps\archiver.exe"],
                r"C:\APPS\ARCHIVER.EXE",
                &[r"C:\Apps\archiver.exe"],
            ),
            [r"C:\Apps\viewer.exe", r"C:\Apps\archiver.exe"]
        );
    }

    #[test]
    fn unknown_default_leaves_the_list_unchanged() {
        assert_eq!(
            merge(&[r"C:\Apps\viewer.exe"], r"C:\Apps\missing.exe", &[]),
            [r"C:\Apps\viewer.exe"]
        );
    }

    #[test]
    fn quoted_paths_match() {
        assert!(same_executable(
            Path::new("\"C:\\Apps\\archiver.exe\""),
            Path::new(r"c:\apps\archiver.exe")
        ));
    }
}
