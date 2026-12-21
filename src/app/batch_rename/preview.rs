use super::destination_checks::{Outcome, Probe};
use super::plan::can_park;
use super::{BatchRenameState, PreviewRow};
use crate::domain::organizer_conflict::{
    validate_organizer_conflict_name, OrganizerConflictNameError,
};
use crate::infrastructure::windows::shell_operations::{
    batch_rename_path_lengths_supported, RenameDestinationKey,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PreviewStatus {
    Ready,
    Duplicate,
    Unavailable,
    SourceUnavailable,
    Invalid(OrganizerConflictNameError),
    PathTooLong,
    NoChanges,
    Checking,
    TimedOut,
    CheckNotStarted,
}

impl Outcome {
    fn value(self) -> Result<bool, PreviewStatus> {
        match self {
            Self::Value(value) => Ok(value),
            Self::Pending => Err(PreviewStatus::Checking),
            Self::SourceUnavailable => Err(PreviewStatus::SourceUnavailable),
            Self::TimedOut => Err(PreviewStatus::TimedOut),
            Self::CannotStart => Err(PreviewStatus::CheckNotStarted),
        }
    }
}

#[derive(Default)]
struct DestinationGroup {
    names: HashMap<String, usize>,
    waiting_for_source: bool,
}

impl BatchRenameState {
    /// Resolve ambiguous sources before generating names, even for methods
    /// that would leave the file unchanged but edit a folder of the same name.
    fn resolve_archive_kinds(&mut self, check: &mut impl FnMut(Probe) -> Outcome) {
        for (path, outcome) in &mut self.archive_sources {
            *outcome = check(Probe::Source(path.clone()));
            match *outcome {
                Outcome::Value(true) => {
                    // Only extend the initial suggestion when first identified
                    // as a directory. Preserve any edits made while waiting.
                    if self.folders.insert(path.clone())
                        && self.sources.first() == Some(path)
                        && path.file_stem().and_then(|s| s.to_str()) == Some(&self.name_template)
                    {
                        if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                            self.name_template = name.to_owned();
                        }
                    }
                }
                Outcome::Value(false) => {
                    self.folders.remove(path);
                }
                _ => {}
            }
        }
    }

    pub(super) fn build_preview(
        &mut self,
        mut normalize: impl FnMut(&Path, String) -> String,
        mut check: impl FnMut(Probe) -> Outcome,
    ) -> Vec<PreviewRow> {
        self.resolve_archive_kinds(&mut check);
        let mut rows = Vec::with_capacity(self.sources.len());
        let mut destinations = BTreeMap::<RenameDestinationKey, DestinationGroup>::new();

        let mut generator = self.name_generator();
        for source in &self.sources {
            let old_name = source
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            // Every row takes its place in the sequence, even one named by hand.
            let generated = generator.next(source);
            let manual = self
                .individual_names
                .get(source)
                .filter(|_| self.edit_individually);
            // A name the method cannot edit keeps its current name.
            let keep = manual.is_none() && generated.is_none();
            let (requested, error) = match (manual, generated) {
                (Some(manual), _) => (
                    manual.clone(),
                    manual
                        .is_empty()
                        .then_some(OrganizerConflictNameError::Empty),
                ),
                (None, Some(generated)) => (generated.name, generated.error),
                (None, None) => (old_name.clone(), None),
            };
            let new_name = normalize(source, requested);
            let archive = self.archive_sources.get(source).copied();
            let mut status = if let Some(error) = error {
                PreviewStatus::Invalid(error)
            } else if keep
                || source
                    .file_name()
                    .is_some_and(|name| name == new_name.as_str())
            {
                // The apparent no-op can still change once the kind is known.
                archive
                    .and_then(|outcome| outcome.value().err())
                    .unwrap_or(PreviewStatus::NoChanges)
            } else {
                match validate_organizer_conflict_name(&new_name) {
                    Err(error) => PreviewStatus::Invalid(error),
                    Ok(()) if source.parent().is_none() => PreviewStatus::Unavailable,
                    Ok(()) => PreviewStatus::Checking,
                }
            };
            if status == PreviewStatus::Checking {
                let dest = source.with_file_name(&new_name);
                status = if !batch_rename_path_lengths_supported(source, &dest) {
                    PreviewStatus::PathTooLong
                } else {
                    let availability =
                        archive.unwrap_or_else(|| check(Probe::Source(source.clone())));
                    match availability.value() {
                        Ok(_) | Err(PreviewStatus::Checking) => {
                            let group = destinations
                                .entry(RenameDestinationKey::new(&dest))
                                .or_default();
                            if availability == Outcome::Pending {
                                group.waiting_for_source = true;
                            } else {
                                *group.names.entry(new_name.clone()).or_default() += 1;
                            }
                            PreviewStatus::Checking
                        }
                        Err(status) => status,
                    }
                };
            }
            rows.push(PreviewRow {
                source: source.clone(),
                old_name,
                new_name,
                status,
            });
        }

        // Rows that may move out of their source. Another row can take that
        // exact name once its occupant has moved.
        let movers: HashMap<PathBuf, usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.status == PreviewStatus::Checking)
            .map(|(index, row)| (row.source.clone(), index))
            .collect();
        let mut occupants = vec![None; rows.len()];
        for (index, row) in rows.iter_mut().enumerate() {
            if row.status != PreviewStatus::Checking {
                continue;
            }
            let dest = row.source.with_file_name(&row.new_name);
            let group = &destinations[&RenameDestinationKey::new(&dest)];
            // A pending origin might still claim this destination. Conversely,
            // an unavailable origin must not block any other row.
            if group.waiting_for_source {
                continue;
            }
            let names = &group.names;
            let unique = if names[&row.new_name] > 1 {
                Err(PreviewStatus::Duplicate)
            } else if names.len() > 1 {
                let parent = dest.parent().unwrap_or(Path::new("")).to_owned();
                match check(Probe::CaseSensitivity(parent)).value() {
                    Ok(false) => Err(PreviewStatus::Duplicate),
                    Ok(true) => Ok(()),
                    Err(status) => Err(status),
                }
            } else {
                Ok(())
            };
            row.status = match unique {
                Err(status) => status,
                Ok(()) => match movers.get(&dest).copied().filter(|&other| other != index) {
                    Some(occupant) => {
                        occupants[index] = Some(occupant);
                        PreviewStatus::Checking
                    }
                    None => destination_status(&row.source, dest, &mut check),
                },
            };
        }
        resolve_occupied_destinations(&mut rows, &occupants);
        rows
    }
}

/// A destination held by another row is free once that row moves. Follow each
/// chain to a row with its own result. A closed cycle moves through a
/// temporary name, so it is ready only when that name fits in its folder.
fn resolve_occupied_destinations(rows: &mut [PreviewRow], occupants: &[Option<usize>]) {
    let mut resolved: Vec<bool> = occupants.iter().map(Option::is_none).collect();
    let mut on_chain = vec![false; rows.len()];
    for start in 0..rows.len() {
        let mut chain = Vec::new();
        let mut next = start;
        // Rows from `cycle_from` on form a cycle that cannot be parked.
        let (status, cycle_from) = loop {
            if resolved[next] {
                let status = match rows[next].status {
                    status @ (PreviewStatus::Ready
                    | PreviewStatus::Checking
                    | PreviewStatus::TimedOut
                    | PreviewStatus::CheckNotStarted) => status,
                    _ => PreviewStatus::Unavailable,
                };
                break (status, chain.len());
            }
            if on_chain[next] {
                // Cycle members share one folder, so any of them can be parked
                // exactly when the first can.
                if can_park(&rows[next].source) {
                    break (PreviewStatus::Ready, chain.len());
                }
                let cycle = chain.iter().position(|&index| index == next);
                break (PreviewStatus::Unavailable, cycle.unwrap_or(0));
            }
            on_chain[next] = true;
            chain.push(next);
            next = occupants[next].expect("unresolved rows wait on an occupant");
        };
        for (position, index) in chain.into_iter().enumerate() {
            rows[index].status = if position >= cycle_from {
                PreviewStatus::PathTooLong
            } else {
                status
            };
            resolved[index] = true;
            on_chain[index] = false;
        }
    }
}

fn destination_status(
    source: &Path,
    dest: PathBuf,
    check: &mut impl FnMut(Probe) -> Outcome,
) -> PreviewStatus {
    match check(Probe::Destination(source.to_owned(), dest)).value() {
        Ok(false) => PreviewStatus::Ready,
        Ok(true) => PreviewStatus::Unavailable,
        Err(status) => status,
    }
}

#[cfg(test)]
mod tests;
