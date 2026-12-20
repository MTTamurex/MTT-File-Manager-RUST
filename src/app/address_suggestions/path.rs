use super::{AddressSuggestions, SuggestionSource};
use crate::domain::file_tag::normalize_tag_path_key;
use crate::infrastructure::windows::environment::expand_environment_strings;
use eframe::egui;
use std::path::{Component, Path, PathBuf, Prefix};

pub(super) fn same_folder(parent: &Path, current: impl AsRef<Path>) -> bool {
    let current = current.as_ref();
    // Match the spelling used by directory change observations. Comparing
    // as Paths also handles redundant separators and `.` components.
    parent == current
        || Path::new(&normalize_tag_path_key(parent)) == Path::new(&normalize_tag_path_key(current))
}

pub(super) fn last_component(input: &str) -> &str {
    input.rsplit(['\\', '/']).next().unwrap_or_default()
}

fn volume(path: &Path) -> Option<Prefix<'_>> {
    match path.components().next()? {
        Component::Prefix(prefix) => Some(prefix.kind()),
        _ => None,
    }
}

pub(super) fn can_list(parent: &Path, current: &str) -> bool {
    match volume(parent) {
        Some(Prefix::Disk(_)) => true,
        // Compare both UNC components in full. Typing or pasting a path must
        // never start a connection to another server or share.
        Some(Prefix::UNC(server, share)) if !share.is_empty() => matches!(
            volume(Path::new(current)),
            Some(Prefix::UNC(open_server, open_share))
                if server.eq_ignore_ascii_case(open_server) && share.eq_ignore_ascii_case(open_share)
        ),
        _ => false,
    }
}

/// Identical strings can represent different actions on Enter.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum EditOrigin {
    CurrentDirectory,
    #[default]
    Typed,
    Completion,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct AddressEdit {
    input: String,
    literal_len: usize,
    pub origin: EditOrigin,
}

impl AddressSuggestions {
    pub(crate) fn edit_snapshot(&self) -> AddressEdit {
        AddressEdit {
            input: self.input.clone(),
            literal_len: self.literal_len,
            origin: self.input_origin,
        }
    }

    pub(crate) fn restore_edit(
        &mut self,
        ctx: &egui::Context,
        input: &mut String,
        current: &str,
        source: SuggestionSource<'_>,
        saved: &AddressEdit,
    ) {
        input.clone_from(&saved.input);
        match saved.origin {
            EditOrigin::Completion => self.restore_completion(ctx, input, current, source),
            EditOrigin::CurrentDirectory => self.reset_for_input(input, current),
            EditOrigin::Typed => {
                // Reuse the listing, but filter from scratch: the restored
                // text may be unrelated to the prefix on the screen.
                self.matches.clear();
                self.input.clone_from(input);
                self.literal_len = saved.literal_len;
                self.edit(ctx, input, current, source);
            }
        }
    }

    /// The displayed filesystem location and any unchanged Tab completion are
    /// already literal, even when the editor is refocused or a typo hides the list.
    pub(crate) fn reset_for_input(&mut self, input: &str, current: &str) {
        let literal_len = if input == current && input.contains('%') {
            input.len()
        } else {
            self.literal_prefix(input).len()
        };
        // Even an incomplete address can own input queued for the next frame.
        *self = Self {
            input: input.to_owned(),
            input_origin: if input == current {
                EditOrigin::CurrentDirectory
            } else {
                EditOrigin::Typed
            },
            literal_len,
            ..Default::default()
        };
    }

    pub(super) fn literal_prefix(&self, input: &str) -> &str {
        let prefix = &self.input[..self.literal_len];
        if input.starts_with(prefix) {
            return prefix;
        }
        // Editing a suffix must not reinterpret a complete %name% earlier
        // in that same component. A partially edited variable is new input.
        let mut end = 0;
        let mut open = false;
        for (i, (old, new)) in prefix.bytes().zip(input.bytes()).enumerate() {
            if old != new {
                break;
            }
            match old {
                b'\\' | b'/' => {
                    end = i + 1;
                    open = false;
                }
                b'%' => {
                    open = !open;
                    if !open {
                        end = i + 1;
                    }
                }
                _ => {}
            }
        }
        &prefix[..end]
    }

    /// Percent signs in a completed directory are part of its name. Only
    /// expand variables in text the user typed after that directory.
    pub(crate) fn expand_input(&self, input: &str) -> String {
        let prefix = self.literal_prefix(input);
        if !prefix.contains('%') {
            return expand_environment_strings(input);
        }
        let mut resolved = prefix.to_owned();
        resolved.push_str(&expand_environment_strings(&input[prefix.len()..]));
        resolved
    }

    pub(super) fn split_path<'a>(
        &self,
        input: &'a str,
        current: &str,
    ) -> Option<(PathBuf, &'a str)> {
        if input.contains(['\0', '*', '?', '"', '<', '>', '|']) {
            return None;
        }
        let (base, prefix) = input.split_at(input.rfind(['\\', '/'])? + 1);
        let parent = PathBuf::from(self.expand_input(base).replace('/', "\\"));
        (parent.is_absolute() && can_list(&parent, current)).then_some((parent, prefix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_the_typed_parent_and_preserves_the_last_component() {
        let state = AddressSuggestions::default();
        for input in [r"C:\Folder\Te", "C:/Folder/Te"] {
            let (folder, prefix) = state.split_path(input, r"D:\").unwrap();
            assert_eq!(folder, Path::new(r"C:\Folder"));
            assert_eq!(prefix, "Te");
        }
        assert_eq!(state.split_path(r"C:\", r"D:\").unwrap().1, "");
        assert_eq!(
            state.split_path(r"C:\Folder\file name", r"D:\").unwrap().1,
            "file name"
        );
        for input in [
            "",
            "T",
            r"relative\T",
            "::computer::",
            r"\\server\share\F",
            r"\\.\C:\F",
        ] {
            assert!(state.split_path(input, r"C:\").is_none());
        }
    }

    #[test]
    fn folder_comparison_handles_case_and_separator_changes_together() {
        let folder = Path::new(r"C:\Folder\Árvore\");
        assert!(same_folder(folder, "c:/FOLDER/árvore"));
        assert!(same_folder(folder, r"C:\folder\.\Árvore"));
        assert!(!same_folder(folder, r"C:\Folder\Árvore2"));
        assert!(!same_folder(folder, r"C:\Folder\Arvore"));
    }

    #[test]
    fn only_the_open_unc_share_can_be_listed() {
        let state = AddressSuggestions::default();
        let current = r"\\server\share\Folder";
        assert!(state.split_path(r"\\server\share\F", current).is_some());
        assert!(state.split_path(r"\\SERVER\Share\F", current).is_some());
        assert!(state.split_path(r"\\server\other\F", current).is_none());
        assert!(state.split_path(r"\\server\share2\F", current).is_none());
        assert!(state.split_path(r"\\other\share\F", current).is_none());
    }

    #[test]
    fn editing_a_completed_component_protects_its_parents_but_expands_new_variables() {
        let input = r"C:\Folder%OS%\Árvore\";
        let state = AddressSuggestions {
            input: input.to_owned(),
            literal_len: input.len(),
            ..Default::default()
        };
        let variable = expand_environment_strings("%OS%");
        assert_eq!(
            state.expand_input(r"C:\Folder%OS%\Água%OS%"),
            format!(r"C:\Folder%OS%\Água{variable}")
        );
        assert_eq!(
            state.expand_input(r"D:\Folder%OS%"),
            format!(r"D:\Folder{variable}")
        );
    }

    #[test]
    fn removing_or_changing_a_completed_separator_keeps_the_folder_literal() {
        let folder = r"C:\Folder%OS%";
        let completed = format!(r"{folder}\");
        let state = AddressSuggestions {
            literal_len: completed.len(),
            input: completed,
            ..Default::default()
        };
        assert_eq!(state.expand_input(folder), folder);
        let input = format!("{folder}/T");
        let (parent, prefix) = state.split_path(&input, folder).unwrap();
        assert_eq!(parent, Path::new(folder));
        assert_eq!(prefix, "T");
    }

    #[test]
    fn editing_a_suffix_keeps_unchanged_literal_variables_in_the_same_name() {
        let current = r"C:\Folder%OS%_Árvore";
        let mut state = AddressSuggestions::default();
        state.reset_for_input(current, current);
        let edited = r"C:\Folder%OS%_Água";
        assert_eq!(state.expand_input(edited), edited);
        let input = format!(r"{edited}\File%OS%");
        assert_eq!(
            state.expand_input(&input),
            format!(r"{edited}\File{}", expand_environment_strings("%OS%"))
        );
        assert_eq!(
            state.expand_input(r"C:\Folder%OS%%OS%"),
            format!(r"C:\Folder%OS%{}", expand_environment_strings("%OS%"))
        );
        assert_eq!(
            state.expand_input(r"C:\Folder%OS%_Árvore\%OS%"),
            format!(r"{current}\{}", expand_environment_strings("%OS%"))
        );
    }

    #[test]
    fn editing_the_open_directory_does_not_expand_percent_signs_in_its_name() {
        let current = r"C:\Folder%OS%";
        let mut state = AddressSuggestions::default();
        state.reset_for_input(current, current);
        assert_eq!(state.expand_input(current), current);
        let (base, prefix) = state.split_path(r"C:\Folder%OS%\T", current).unwrap();
        assert_eq!(base, Path::new(current));
        assert_eq!(prefix, "T");
        assert_eq!(
            state.expand_input("%OS%"),
            expand_environment_strings("%OS%")
        );
    }
}
