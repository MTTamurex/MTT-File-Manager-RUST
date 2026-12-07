//! Batch rename state and name-generation logic.

mod destination_checks;
pub(crate) use destination_checks::{check_before_rename, CheckStatus};
use destination_checks::{DestinationChecks, Probe};

use crate::infrastructure::windows::shell_operations::RenameDestinationKey;
use rust_i18n::t;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

// ── Enums ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum NumberPosition {
    Suffix,
    Prefix,
}

impl NumberPosition {
    pub fn display_name(&self) -> String {
        match self {
            NumberPosition::Suffix => t!("batch_rename.pos_suffix").to_string(),
            NumberPosition::Prefix => t!("batch_rename.pos_prefix").to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NumberSeparator {
    Parentheses,
    Underscore,
    Dash,
    Space,
    None,
}

impl NumberSeparator {
    pub fn display_name(&self) -> String {
        match self {
            NumberSeparator::Parentheses => t!("batch_rename.sep_parentheses").to_string(),
            NumberSeparator::Underscore => t!("batch_rename.sep_underscore").to_string(),
            NumberSeparator::Dash => t!("batch_rename.sep_dash").to_string(),
            NumberSeparator::Space => t!("batch_rename.sep_space").to_string(),
            NumberSeparator::None => t!("batch_rename.sep_none").to_string(),
        }
    }
}

// ── PreviewRow ───────────────────────────────────────────────────────────────

/// One row in the live preview table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewRow {
    pub source: PathBuf,
    pub old_name: String,
    pub new_name: String,
    /// true if the generated destination already exists on disk or another row
    /// in this batch generates the same destination path.
    pub conflict: bool,
}

// ── BatchRenameState ─────────────────────────────────────────────────────────

#[derive(Debug)]
pub struct BatchRenameState {
    /// Ordered list of files to rename (user may reorder via drag).
    pub sources: Vec<PathBuf>,
    /// Base name template (no extension).
    pub name_template: String,
    pub edit_individually: bool,
    pub individual_names: HashMap<PathBuf, String>,
    destination_checks: DestinationChecks,
    pub(crate) confirming_preview: Option<Vec<PreviewRow>>,
    pub(crate) window_size_initialized: bool,
    pub position: NumberPosition,
    pub separator: NumberSeparator,
    pub start: u32,
    pub step: u32,
    /// Zero-padding width (0 = no padding).
    pub padding: usize,
    /// Source row for the active drag, `None` when idle.
    pub dragging_idx: Option<usize>,
}

impl BatchRenameState {
    /// Creates a new state seeded with `sources`.
    /// The name template defaults to the stem of the first file.
    pub fn new(sources: Vec<PathBuf>) -> Self {
        let name_template = sources
            .first()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();

        Self {
            sources,
            name_template,
            edit_individually: false,
            individual_names: HashMap::new(),
            destination_checks: DestinationChecks::default(),
            confirming_preview: None,
            window_size_initialized: false,
            position: NumberPosition::Suffix,
            separator: NumberSeparator::Parentheses,
            start: 1,
            step: 1,
            padding: 0,
            dragging_idx: None,
        }
    }

    /// Returns `true` if any row in `preview` has a naming conflict.
    pub fn has_conflicts(preview: &[PreviewRow]) -> bool {
        preview.iter().any(|r| r.conflict)
    }

    /// Generates the ordered list of (old_name, new_name, conflict) triples.
    ///
    /// Conflict detection:
    /// - The generated destination path exists on disk, OR
    /// - another row in this same batch generates the same destination path.
    #[cfg(test)]
    pub fn compute_preview(&self) -> Vec<PreviewRow> {
        self.build_preview(|_, name| name, |probe| probe.run())
    }

    pub(crate) fn initial_preview(
        &self,
        normalize: impl FnMut(&Path, String) -> String,
    ) -> Vec<PreviewRow> {
        self.build_preview(normalize, |_| false)
    }

    pub(crate) fn live_preview(
        &mut self,
        normalize: impl FnMut(&Path, String) -> String,
    ) -> (Vec<PreviewRow>, CheckStatus) {
        let mut checks = std::mem::take(&mut self.destination_checks);
        let preview = self.build_preview(normalize, |probe| checks.lookup(probe));
        let status = checks.finish_frame();
        self.destination_checks = checks;
        (preview, status)
    }

    pub(crate) fn request_apply(&mut self, preview: &[PreviewRow]) -> bool {
        if self.destination_checks.recheck_occupied() {
            self.confirming_preview = Some(preview.to_vec());
            return false;
        }
        true
    }

    fn build_preview(
        &self,
        mut normalize: impl FnMut(&Path, String) -> String,
        mut check: impl FnMut(Probe) -> bool,
    ) -> Vec<PreviewRow> {
        struct PendingRow {
            source: PathBuf,
            old_name: String,
            new_name: String,
            dest: Option<PathBuf>,
        }

        let mut pending = Vec::with_capacity(self.sources.len());
        let mut dest_counts: BTreeMap<RenameDestinationKey, HashMap<String, usize>> =
            BTreeMap::new();
        let mut n = self.start as u64;

        for source in &self.sources {
            let old_name = source
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();

            let ext = source.extension().and_then(|s| s.to_str()).unwrap_or("");

            let num_str = if self.padding > 0 {
                format!("{:0>width$}", n, width = self.padding)
            } else {
                n.to_string()
            };

            let manual_name = self
                .individual_names
                .get(source)
                .filter(|_| self.edit_individually);
            let new_name = manual_name
                .cloned()
                .unwrap_or_else(|| self.build_new_name(&self.name_template, &num_str, ext));
            let new_name = normalize(source, new_name);
            let valid = (manual_name.is_some() || !self.name_template.is_empty())
                && crate::domain::organizer_conflict::validate_organizer_conflict_name(&new_name)
                    .is_ok();
            let dest = source.parent().filter(|_| valid).map(|p| p.join(&new_name));
            if let Some(dest) = &dest {
                *dest_counts
                    .entry(RenameDestinationKey::new(dest))
                    .or_default()
                    .entry(new_name.clone())
                    .or_default() += 1;
            }

            pending.push(PendingRow {
                source: source.clone(),
                old_name,
                new_name,
                dest,
            });

            n = n.saturating_add(self.step as u64);
        }

        pending
            .into_iter()
            .map(|mut row| {
                let conflict = row.dest.take().is_none_or(|dest| {
                    let names = &dest_counts[&RenameDestinationKey::new(&dest)];
                    let duplicate = names[&row.new_name] > 1
                        || (names.len() > 1
                            && !dest.parent().is_some_and(|parent| {
                                check(Probe::CaseSensitivity(parent.to_owned()))
                            }));
                    duplicate || check(Probe::Destination(row.source.clone(), dest))
                });

                PreviewRow {
                    source: row.source,
                    old_name: row.old_name,
                    new_name: row.new_name,
                    conflict,
                }
            })
            .collect()
    }

    // ── Private helpers ───────────────────────────────────────────────────────

    fn build_new_name(&self, base: &str, num_str: &str, ext: &str) -> String {
        let ext_suffix = if ext.is_empty() {
            String::new()
        } else {
            format!(".{}", ext)
        };

        match (&self.position, &self.separator) {
            (NumberPosition::Suffix, NumberSeparator::Parentheses) => {
                format!("{} ({}){}", base, num_str, ext_suffix)
            }
            (NumberPosition::Suffix, NumberSeparator::Underscore) => {
                format!("{}_{}{}", base, num_str, ext_suffix)
            }
            (NumberPosition::Suffix, NumberSeparator::Dash) => {
                format!("{}-{}{}", base, num_str, ext_suffix)
            }
            (NumberPosition::Suffix, NumberSeparator::Space) => {
                format!("{} {}{}", base, num_str, ext_suffix)
            }
            (NumberPosition::Suffix, NumberSeparator::None) => {
                format!("{}{}{}", base, num_str, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::Parentheses) => {
                format!("({}) {}{}", num_str, base, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::Underscore) => {
                format!("{}_{}{}", num_str, base, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::Dash) => {
                format!("{}-{}{}", num_str, base, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::Space) => {
                format!("{} {}{}", num_str, base, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::None) => {
                format!("{}{}{}", num_str, base, ext_suffix)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[test]
    fn shortcut_conflicts_use_the_name_sent_to_the_worker() {
        use crate::domain::network_location::{NetworkLocation, NetworkLocationKind};
        let link = NetworkLocation {
            shortcut_path: "first.lnk".into(),
            path: "folder".into(),
            label: "first".into(),
            kind: NetworkLocationKind::LinkFile,
        };
        let mut state = BatchRenameState::new(vec!["first.lnk".into(), "second.lnk".into()]);
        state.edit_individually = true;
        state
            .individual_names
            .insert("first.lnk".into(), "project".into());
        state
            .individual_names
            .insert("second.lnk".into(), "project.lnk".into());
        let preview = state.build_preview(|_, name| link.rename_filename(&name), |_| false);
        assert!(preview
            .iter()
            .all(|r| r.conflict && r.new_name == "project.lnk"));
    }

    #[test]
    fn differently_cased_destinations_follow_the_directory_policy() {
        let dir = PathBuf::from("folder");
        let first = dir.join("first.txt");
        let second = dir.join("second.txt");
        let third = dir.join("third.txt");
        let mut state = BatchRenameState::new(vec![first.clone(), second.clone(), third.clone()]);
        state.edit_individually = true;
        state.individual_names.insert(first, "report.txt".into());
        state.individual_names.insert(second, "Report.txt".into());
        state.individual_names.insert(third, "Report.txt".into());

        let insensitive = state.build_preview(|_, name| name, |_| false);
        assert!(insensitive.iter().all(|row| row.conflict));

        let sensitive = state.build_preview(
            |_, name| name,
            |probe| match probe {
                Probe::CaseSensitivity(parent) => {
                    assert_eq!(parent, dir);
                    true
                }
                Probe::Destination(..) => false,
            },
        );
        assert!(!sensitive[0].conflict);
        assert!(sensitive[1..].iter().all(|row| row.conflict));
        state.sources.pop();
        let sensitive = state.build_preview(
            |_, name| name,
            |probe| matches!(probe, Probe::CaseSensitivity(_)),
        );
        assert!(sensitive.iter().all(|row| !row.conflict));
    }

    #[test]
    fn windows_name_comparison_keeps_kelvin_sign_distinct() {
        let first = PathBuf::from("first.txt");
        let second = PathBuf::from("second.txt");
        let mut state = BatchRenameState::new(vec![first.clone(), second.clone()]);
        state.edit_individually = true;
        state.individual_names.insert(first, "K.txt".into());
        state
            .individual_names
            .insert(second.clone(), "\u{212a}.txt".into());

        let preview = state.build_preview(|_, name| name, |_| false);
        assert!(preview.iter().all(|row| !row.conflict));

        state.individual_names.insert(second, "k.txt".into());
        let preview = state.build_preview(|_, name| name, |_| false);
        assert!(preview.iter().all(|row| row.conflict));
    }

    #[test]
    fn individual_names_follow_sources_and_share_preview_validation() {
        let first = PathBuf::from("first.txt");
        let second = PathBuf::from("second.txt");
        let mut state = BatchRenameState::new(vec![first.clone(), second.clone()]);
        state.edit_individually = true;
        state
            .individual_names
            .insert(first.clone(), "custom.txt".into());
        state.sources.swap(0, 1);
        state.name_template = "generated".into();
        let preview = state.compute_preview();
        assert_eq!(preview[0].new_name, "generated (1).txt");
        assert_eq!(preview[1].new_name, "custom.txt");
        state
            .individual_names
            .insert(second.clone(), "CUSTOM.txt".into());
        assert!(state.compute_preview().iter().all(|r| r.conflict));
        for invalid in ["", "../outside.txt", "NUL.txt"] {
            state
                .individual_names
                .insert(second.clone(), invalid.into());
            assert!(state.compute_preview()[0].conflict);
        }
        state.edit_individually = false;
        assert_eq!(state.compute_preview()[1].new_name, "generated (2).txt");
    }

    #[test]
    fn selected_source_destination_is_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let source_one = dir.path().join("Photo1.txt");
        let source_two = dir.path().join("Photo2.txt");
        File::create(&source_one).unwrap();
        File::create(&source_two).unwrap();

        let mut state = BatchRenameState::new(vec![source_one, source_two]);
        state.name_template = "Photo".to_string();
        state.separator = NumberSeparator::None;
        state.start = 2;
        state.step = 1;

        let preview = state.compute_preview();

        assert!(preview[0].conflict);
        assert!(!preview[1].conflict);
    }

    #[test]
    fn no_op_rename_is_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Photo1.txt");
        File::create(&source).unwrap();

        let mut state = BatchRenameState::new(vec![source]);
        state.name_template = "Photo".to_string();
        state.separator = NumberSeparator::None;
        state.start = 1;

        let preview = state.compute_preview();

        assert!(preview[0].conflict);
    }

    #[test]
    fn duplicate_destinations_in_same_batch_are_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let source_one = dir.path().join("A.txt");
        let source_two = dir.path().join("B.txt");
        File::create(&source_one).unwrap();
        File::create(&source_two).unwrap();

        let mut state = BatchRenameState::new(vec![source_one, source_two]);
        state.name_template = "Photo".to_string();
        state.separator = NumberSeparator::None;
        state.start = 1;
        state.step = 0;

        let preview = state.compute_preview();

        assert!(preview.iter().all(|row| row.conflict));
    }
}
