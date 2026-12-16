//! Prepare destination directories before file transfers start.
use crate::{plan, replacement, Progress};
use std::{io, path::Path, sync::atomic::Ordering};

pub(crate) fn prepare(directory: &Path, merge: bool, progress: &Progress) -> io::Result<()> {
    let parent = directory
        .parent()
        .ok_or_else(|| io::Error::other("Invalid parent"))?;
    plan::check_path(parent)?;
    let _pins = replacement::pin_parents(parent)?;
    // A preflight merge never authorizes a late-created directory or link.
    if merge {
        plan::check_path(directory)?;
        if !directory.is_dir() {
            return Err(io::Error::other("Merge target changed"));
        }
    } else {
        std::fs::create_dir(directory)?;
        progress.directories_created.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}
