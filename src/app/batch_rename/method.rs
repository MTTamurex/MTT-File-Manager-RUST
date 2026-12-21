//! The naming methods offered by the batch rename dialog.

use super::dates::standardize_dates;
use super::renumber::renumber_first;
use super::BatchRenameState;
use regex::Regex;
use rust_i18n::t;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameMethod {
    /// A base name plus a sequence number.
    Template,
    /// Find and replace text or a regular expression.
    Replace,
    /// Replace the first number already in each name with a sequence.
    Renumber,
    /// Rewrite dates already in each name as `YYYY-MM-DD`.
    Dates,
}

impl RenameMethod {
    pub const ALL: [Self; 4] = [Self::Template, Self::Replace, Self::Renumber, Self::Dates];

    pub fn display_name(&self) -> String {
        match self {
            RenameMethod::Template => t!("batch_rename.method_template").to_string(),
            RenameMethod::Replace => t!("batch_rename.method_replace").to_string(),
            RenameMethod::Renumber => t!("batch_rename.method_renumber").to_string(),
            RenameMethod::Dates => t!("batch_rename.method_dates").to_string(),
        }
    }
}

/// A name produced by the selected method.
pub(crate) struct GeneratedName {
    pub name: String,
    /// The part of the name the method writes came out empty.
    pub empty: bool,
}

/// Produces each file's name in list order. Built once per pass so the
/// replace pattern is looked up once rather than for every row.
pub(crate) struct NameGenerator<'a> {
    state: &'a BatchRenameState,
    pattern: Option<Regex>,
    /// Rows seen so far, which number the template method.
    rows: u64,
    /// Names renumbered so far. Names without a number do not take one.
    renumbered: u64,
}

impl BatchRenameState {
    pub(crate) fn name_generator(&self) -> NameGenerator<'_> {
        let pattern = match self.method {
            RenameMethod::Replace => self.replace.pattern().ok().flatten(),
            _ => None,
        };
        NameGenerator {
            state: self,
            pattern,
            rows: 0,
            renumbered: 0,
        }
    }

    /// The sequence value for the item at `position`.
    pub(super) fn sequence_value(&self, position: u64) -> u64 {
        u64::from(self.start).saturating_add(position.saturating_mul(u64::from(self.step)))
    }
}

impl NameGenerator<'_> {
    /// The name for `source`, the next item in list order. `None` when the
    /// method edits the current name but that name is not valid Unicode, so
    /// it could not be written back unchanged.
    pub(crate) fn next(&mut self, source: &Path) -> Option<GeneratedName> {
        let state = self.state;
        let position = self.rows;
        self.rows += 1;
        if state.method == RenameMethod::Template {
            return Some(GeneratedName {
                name: state.template_name(source, position),
                empty: state.name_template.is_empty(),
            });
        }
        let (stem, extension) = split_name(source, state.folders.contains(source))?;
        let generated = match state.method {
            RenameMethod::Template => unreachable!("handled above"),
            RenameMethod::Replace => {
                let include_extension = state.replace.include_extension;
                let target = if include_extension {
                    format!("{stem}{extension}")
                } else {
                    stem.to_owned()
                };
                let replaced = match &self.pattern {
                    Some(pattern) => state.replace.apply(pattern, &target),
                    None => target,
                };
                let empty = replaced.is_empty();
                GeneratedName {
                    name: if include_extension {
                        replaced
                    } else {
                        replaced + extension
                    },
                    empty,
                }
            }
            RenameMethod::Renumber => {
                let number = state.sequence_value(self.renumbered);
                let stem = match renumber_first(stem, number, state.padding) {
                    Some(renumbered) => {
                        self.renumbered += 1;
                        renumbered
                    }
                    None => stem.to_owned(),
                };
                GeneratedName {
                    name: stem + extension,
                    empty: false,
                }
            }
            RenameMethod::Dates => GeneratedName {
                name: standardize_dates(stem, state.date_order) + extension,
                empty: false,
            },
        };
        Some(generated)
    }
}

/// The name before its extension, and the extension with its dot (empty when
/// there is none), so the two always join back into the original name. A
/// folder's name has no extension: the text after its last dot is part of it.
fn split_name(source: &Path, folder: bool) -> Option<(&str, &str)> {
    let name = source.file_name()?.to_str()?;
    if folder {
        return Some((name, ""));
    }
    let stem = Path::new(name).file_stem().and_then(|stem| stem.to_str())?;
    Some((stem, &name[stem.len()..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::batch_rename::DayMonthOrder;
    use std::path::PathBuf;

    fn names(state: &BatchRenameState) -> Vec<String> {
        let mut generator = state.name_generator();
        state
            .sources
            .iter()
            .map(|source| generator.next(source).unwrap().name)
            .collect()
    }

    fn state(names: &[&str], method: RenameMethod) -> BatchRenameState {
        let mut state = BatchRenameState::new(
            names
                .iter()
                .map(|name| PathBuf::from("folder").join(name))
                .collect(),
        );
        state.method = method;
        state
    }

    #[test]
    fn replace_leaves_the_extension_unless_asked() {
        let mut state = state(&["photo.photo"], RenameMethod::Replace);
        state.replace.find = "photo".into();
        state.replace.replacement = "image".into();
        assert_eq!(names(&state), ["image.photo"]);
        state.replace.include_extension = true;
        assert_eq!(names(&state), ["image.image"]);
    }

    #[test]
    fn replace_reports_an_emptied_name() {
        let mut state = state(&["draft.txt"], RenameMethod::Replace);
        state.replace.find = "draft".into();
        let mut generator = state.name_generator();
        let generated = generator.next(&state.sources[0]).unwrap();
        assert_eq!(generated.name, ".txt");
        assert!(generated.empty);
    }

    #[test]
    fn an_invalid_regex_keeps_every_name() {
        let mut state = state(&["a.txt", "b.txt"], RenameMethod::Replace);
        state.replace.find = "(".into();
        state.replace.use_regex = true;
        assert_eq!(names(&state), ["a.txt", "b.txt"]);
    }

    #[test]
    fn renumber_skips_names_without_numbers_in_the_sequence() {
        let mut state = state(
            &["clip 04.mp4", "notes.txt", "clip 09.mp4", "track2.mp3"],
            RenameMethod::Renumber,
        );
        state.start = 1;
        state.step = 1;
        assert_eq!(
            names(&state),
            ["clip 01.mp4", "notes.txt", "clip 02.mp4", "track3.mp3"]
        );
    }

    #[test]
    fn dates_are_rewritten_in_the_name_only() {
        let mut state = state(&["scan 03.04.2024.20240101"], RenameMethod::Dates);
        state.date_order = DayMonthOrder::DayFirst;
        assert_eq!(names(&state), ["scan 2024-04-03.20240101"]);
    }

    #[test]
    fn a_folder_name_has_no_extension() {
        let mut state = state(&["Trip 03.04.2024", "Trip 05.04.2024"], RenameMethod::Dates);
        state.folders.insert(state.sources[0].clone());
        assert_eq!(names(&state), ["Trip 2024-04-03", "Trip 05.04.2024"]);
    }

    #[cfg(windows)]
    #[test]
    fn a_name_that_is_not_unicode_is_left_to_the_template_method() {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        // "a" followed by an unpaired surrogate, then ".txt".
        let name = OsString::from_wide(&[0x61, 0xD800, 0x2E, 0x74, 0x78, 0x74]);
        let mut state = state(&[], RenameMethod::Replace);
        state.sources = vec![PathBuf::from("folder").join(name)];
        state.replace.find = "a".into();
        assert!(state.name_generator().next(&state.sources[0]).is_none());
        let rows = state.build_preview(|_, name| name, |_| panic!("a kept name needs no check"));
        assert_eq!(
            rows[0].status,
            crate::app::batch_rename::PreviewStatus::NoChanges
        );
        state.method = RenameMethod::Template;
        assert!(state.name_generator().next(&state.sources[0]).is_some());
    }

    #[test]
    fn template_numbers_every_row() {
        let mut state = state(&["a.txt", "b"], RenameMethod::Template);
        state.name_template = "file".into();
        assert_eq!(names(&state), ["file (1).txt", "file (2)"]);
    }

    #[test]
    fn a_folder_suggests_its_whole_name_as_the_base_name() {
        let folder = PathBuf::from("folder").join("Project.Final");
        let file = PathBuf::from("folder").join("notes.txt");
        let state =
            BatchRenameState::with_folders(vec![folder.clone(), file.clone()], [folder].into());
        assert_eq!(state.name_template, "Project.Final");
        assert_eq!(BatchRenameState::new(vec![file]).name_template, "notes");
    }

    #[test]
    fn template_does_not_keep_text_after_a_dot_in_a_folder_name() {
        let mut state = state(&["Project.Final", "notes.txt"], RenameMethod::Template);
        state.folders.insert(state.sources[0].clone());
        state.name_template = "Name".into();
        assert_eq!(names(&state), ["Name (1)", "Name (2).txt"]);
    }
}
