//! Preflight conflict resolution and reserved names. Links are refused before
//! any question, including when a remembered answer is available.
use crate::{
    conflicts::{Conflict, ConflictAction, ConflictKind},
    plan, Progress,
};
use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

pub(crate) enum Target {
    Absent,
    KeepBoth(PathBuf),
    Merge(Option<(u64, u64)>),
    Replace(PathBuf, crate::replacement::Snapshot),
    Skip,
}

pub(crate) fn key(path: &Path) -> String {
    path.as_os_str().to_string_lossy().to_lowercase()
}

pub(crate) fn directory_identity(path: &Path) -> io::Result<(u64, u64)> {
    // Check every component without following reparse points. Release the
    // handles before asking, so a decision never blocks a concurrent rename.
    let pins = crate::replacement::pin_parents(path)?;
    let directory = pins
        .last()
        .ok_or_else(|| io::Error::other("Directory was not pinned"))?;
    crate::replacement::identity(directory, &directory.metadata()?)
}

pub(crate) fn choose(
    source: &Path,
    destination: &Path,
    directory: bool,
    reserved: &HashSet<String>,
    report: &plan::ReportPaths,
    progress: &Progress,
) -> io::Result<Target> {
    let queued = reserved.contains(&key(destination));
    let existing = match std::fs::symlink_metadata(destination) {
        Ok(metadata) => {
            plan::check_path(destination)?;
            Some(metadata)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if !queued && existing.is_none() {
        return Ok(Target::Absent);
    }
    let kind = if queued {
        ConflictKind::Queued
    } else if key(source) == key(destination) {
        ConflictKind::SamePath
    } else if let Some(metadata) = &existing {
        if directory && metadata.is_dir() {
            if crate::path_resolution::contains_directory(source, destination)? {
                ConflictKind::SamePath
            } else {
                ConflictKind::Directory
            }
        } else if !directory && metadata.is_file() {
            if crate::replacement::same_file(source, destination)? {
                ConflictKind::SamePath
            } else {
                ConflictKind::File
            }
        } else {
            ConflictKind::TypeMismatch
        }
    } else {
        ConflictKind::Queued
    };
    let request = Conflict {
        id: 0,
        source: source.to_path_buf(),
        destination: destination.to_path_buf(),
        kind,
    };
    let replacement = if kind == ConflictKind::File {
        Some(crate::replacement::Snapshot::capture(destination)?)
    } else {
        None
    };
    let fail_target = |error| progress.fail_at(&report.destination(destination), error);
    let merge_directory = (cfg!(windows) && kind == ConflictKind::Directory)
        .then(|| directory_identity(destination))
        .transpose()
        .map_err(fail_target)?;
    Ok(match progress.conflicts.ask(request, progress)? {
        ConflictAction::Replace => {
            let snapshot =
                replacement.ok_or_else(|| io::Error::other("Replacement was not authorized"))?;
            snapshot.validate(destination)?;
            Target::Replace(destination.to_path_buf(), snapshot)
        }
        ConflictAction::Merge => {
            if let Some(expected) = merge_directory {
                if directory_identity(destination).map_err(fail_target)? != expected {
                    return Err(fail_target(io::Error::other(
                        "Merge target changed during confirmation",
                    )));
                }
            }
            Target::Merge(merge_directory)
        }
        ConflictAction::KeepBoth => {
            Target::KeepBoth(unique_name(destination, directory, reserved, progress)?)
        }
        ConflictAction::Skip => {
            progress.items_skipped.fetch_add(1, Ordering::Relaxed);
            Target::Skip
        }
        ConflictAction::Cancel => return Err(io::ErrorKind::Interrupted.into()),
    })
}

fn unique_name(
    path: &Path,
    directory: bool,
    reserved: &HashSet<String>,
    progress: &Progress,
) -> io::Result<PathBuf> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Invalid target parent"))?;
    let stem = if directory {
        path.file_name()
    } else {
        path.file_stem()
    }
    .ok_or_else(|| io::Error::other("Invalid target name"))?;
    for index in 2u64.. {
        crate::check_cancel(progress)?;
        let mut name = OsString::from(stem);
        name.push(format!(" ({index})"));
        if !directory {
            if let Some(extension) = path.extension() {
                name.push(".");
                name.push(extension);
            }
        }
        let candidate = parent.join(name);
        if reserved.contains(&key(&candidate)) {
            continue;
        }
        match plan::require_absent(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("No available target name"))
}
