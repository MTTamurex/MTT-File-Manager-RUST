//! Bind preparation and later I/O to planned sources and approved merge targets.
use crate::{plan, replacement, Progress, Summary};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct Identity {
    // Both pin helpers open the whole path in volume-to-leaf order.
    index: usize,
    id: (u64, u64),
}

impl Identity {
    fn validate(&self, pins: &[File], message: &'static str) -> io::Result<()> {
        let file = pins
            .get(self.index)
            .ok_or_else(|| io::Error::other(message))?;
        if replacement::identity(file, &file.metadata()?)? != self.id {
            return Err(io::Error::other(message));
        }
        Ok(())
    }
}

// Share identities, never open handles, across decisions. An inner directory
// can be moved intact into a substituted outer directory.
pub(crate) struct Source {
    parent: Option<Arc<Self>>,
    path: PathBuf,
    id: Option<Identity>,
    pub(crate) pin_on_copy: bool,
}

impl Source {
    pub(crate) fn new(
        parent: Option<Arc<Self>>,
        path: &Path,
        id: Option<(u64, u64)>,
        confirmed: bool,
    ) -> Self {
        Self {
            pin_on_copy: confirmed || parent.as_ref().is_some_and(|parent| parent.pin_on_copy),
            parent,
            path: path.to_owned(),
            id: id.map(|id| Identity {
                index: path.ancestors().count() - 1,
                id,
            }),
        }
    }

    fn ancestors(&self) -> impl Iterator<Item = &Self> {
        std::iter::successors(Some(self), |source| source.parent.as_deref())
    }

    pub(crate) fn check(&self, pins: &[File]) -> io::Result<()> {
        for source in self.ancestors() {
            if let Some(id) = &source.id {
                id.validate(pins, "Source directory changed after preflight")?;
            }
        }
        Ok(())
    }

    pub(crate) fn pin(&self) -> io::Result<Vec<File>> {
        #[cfg(windows)]
        let pins = crate::moving::source::pin_selected(&self.path, self.ancestors().count())?;
        #[cfg(not(windows))]
        let pins = replacement::pin_parents(&self.path)?;
        self.check(&pins)?;
        Ok(pins)
    }
}

pub(crate) struct Merge {
    parent: Option<Arc<Self>>,
    root_changed: Option<Arc<AtomicBool>>,
    target_id: Option<Identity>,
}

impl Merge {
    pub(crate) fn new(
        parent: Option<Arc<Self>>,
        root: bool,
        target: &Path,
        target_id: Option<(u64, u64)>,
    ) -> Self {
        let root_changed = if root {
            Some(Arc::new(AtomicBool::new(false)))
        } else {
            parent.as_ref().and_then(|merge| merge.root_changed.clone())
        };
        Self {
            parent,
            root_changed,
            target_id: target_id.map(|id| Identity {
                index: target.ancestors().count() - 1,
                id,
            }),
        }
    }

    // All nested merges share the top-level decision. Count its first actual
    // change, even if the operation stops before the next phase.
    pub(crate) fn record_change(&self, count: &mut usize) {
        if let Some(changed) = &self.root_changed {
            *count += usize::from(!changed.swap(true, Ordering::Relaxed));
        }
    }

    fn ancestors(&self) -> impl Iterator<Item = &Self> {
        std::iter::successors(Some(self), |merge| merge.parent.as_deref())
    }

    pub(crate) fn pin_target(&self, path: &Path) -> io::Result<Vec<File>> {
        let pins = pin(path)?;
        for merge in self.ancestors() {
            if let Some(id) = &merge.target_id {
                id.validate(&pins, "Merge target changed after confirmation")?;
            }
        }
        Ok(pins)
    }
}

fn pin(path: &Path) -> io::Result<Vec<File>> {
    // FILE_LIST_DIRECTORY with no delete sharing keeps the checked names
    // stable through creation, publication or removal on Windows.
    #[cfg(windows)]
    return crate::moving::source::pin_parents(path);
    #[cfg(not(windows))]
    replacement::pin_parents(path)
}

fn prepare_target(directory: &plan::Directory, progress: &Progress) -> io::Result<()> {
    let path = &directory.destination;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Invalid parent"))?;
    plan::check_path(parent)?;
    let _pins = match &directory.merges {
        Some(merges) => merges.pin_target(if directory.merge { path } else { parent })?,
        None => replacement::pin_parents(parent)?,
    };
    if directory.merge {
        plan::check_path(path)?;
        if !path.is_dir() {
            return Err(io::Error::other("Merge target changed"));
        }
    } else {
        std::fs::create_dir(path)?;
        progress.directories_created.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

pub(crate) fn prepare(
    directory: &plan::Directory,
    report: &plan::ReportPaths,
    progress: &Progress,
    summary: &mut Summary,
) -> bool {
    if progress.checkpoint().is_err() {
        summary.cancelled = true;
        return false;
    }
    let _source_pins;
    if let Some(source) = &directory.source {
        match source.pin() {
            Ok(pins) => _source_pins = pins,
            Err(error) => {
                summary.record_failure(report.source(&source.path), error);
                return false;
            }
        }
    }
    let path = &directory.destination;
    if let Err(error) = prepare_target(directory, progress) {
        summary.record_failure(report.destination(path), error);
        return false;
    }
    if directory.merge {
        summary.merged_directories.push(report.destination(path));
    } else if directory.root {
        summary.destinations.push(path.clone());
    } else if let Some(merges) = &directory.merges {
        merges.record_change(&mut summary.merged_roots);
    }
    true
}
