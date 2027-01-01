//! Native extraction of whole archives and selected entries. All formats share selection,
//! resource limits, controlled file creation, progress and cancellation.
mod destination;
mod limits;
mod output;
mod rar;
mod selection;
mod seven_zip;
mod tar_archive;
mod zip_archive;
mod zone;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::domain::file_entry::{canonical_archive_extension, split_archive_path};
pub(crate) use destination::{suggested_destination, valid_destination};
use limits::{check_cancel, limit_exceeded, Budget, EntryWriter};
use output::OutputTree;
use selection::Selection;
use zone::Zone;

#[derive(Clone, Debug)]
pub struct ExtractionProgress {
    pub archive_name: String,
    pub current_file: String,
    pub extracted: usize,
    /// Zero means the total is not yet known, e.g. for streaming TAR files.
    pub total: usize,
}

pub type SharedExtractionProgress = Arc<Mutex<Option<ExtractionProgress>>>;
pub type ExtractionCancelFlag = Arc<AtomicBool>;

pub fn new_shared_progress() -> SharedExtractionProgress {
    Arc::new(Mutex::new(None))
}

pub fn new_cancel_flag() -> ExtractionCancelFlag {
    Arc::new(AtomicBool::new(false))
}

#[derive(Debug, PartialEq, Eq)]
pub enum ExtractionProblem {
    Cancelled,
    Limit,
    InvalidArchive,
    Zone,
    Io,
}

#[derive(Debug)]
pub struct ExtractionFailure {
    pub problem: ExtractionProblem,
    pub completed: usize,
}

fn format(path: &Path) -> Option<&'static str> {
    canonical_archive_extension(path.file_name()?.to_str()?).filter(|extension| {
        matches!(
            *extension,
            "zip" | "7z" | "rar" | "tar" | "tar.gz" | "tar.bz2" | "tar.xz" | "tar.zst"
        )
    })
}

pub fn has_native_support(paths: &[PathBuf]) -> bool {
    paths
        .iter()
        .all(|path| split_archive_path(path).is_some_and(|(archive, _)| supports_archive(&archive)))
}

pub(crate) fn supports_archive(path: &Path) -> bool {
    format(path).is_some()
}

pub(crate) fn extract_all(
    archive: &Path,
    dest_folder: &Path,
    progress: &SharedExtractionProgress,
    cancel: &ExtractionCancelFlag,
) -> Result<(), ExtractionFailure> {
    run_extraction(progress, cancel, |budget| {
        check_cancel(cancel)?;
        Job {
            output: OutputTree::prepare(dest_folder, cancel)?,
            budget,
            progress,
            cancel,
            zone: None,
        }
        .extract_selection(archive, Selection::all())
    })
}

/// A failure can follow successfully completed entries. Those files remain
/// visible, and only the current, unfinished output is discarded.
pub fn extract_files_from_archive(
    paths: &[PathBuf],
    dest_folder: &Path,
    progress: &SharedExtractionProgress,
    cancel: &ExtractionCancelFlag,
) -> Result<(), ExtractionFailure> {
    run_extraction(progress, cancel, |budget| {
        check_cancel(cancel)?;
        let mut groups: HashMap<PathBuf, Vec<String>> = HashMap::new();
        for path in paths {
            check_cancel(cancel)?;
            let (archive, internal) =
                split_archive_path(path).ok_or(io::ErrorKind::InvalidInput)?;
            groups.entry(archive).or_default().push(internal);
        }
        if groups.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }

        let mut job = Job {
            output: OutputTree::open(dest_folder)?,
            budget,
            progress,
            cancel,
            zone: None,
        };
        for (path, names) in groups {
            let paths: Vec<_> = names.iter().map(String::as_str).collect();
            job.extract(&path, &paths)?;
        }
        Ok(())
    })
}

fn run_extraction(
    progress: &SharedExtractionProgress,
    cancel: &ExtractionCancelFlag,
    run: impl FnOnce(&mut Budget) -> io::Result<()>,
) -> Result<(), ExtractionFailure> {
    let mut budget = Budget::default();
    let result = run(&mut budget);
    if let Ok(mut state) = progress.lock() {
        *state = None;
    }
    result.map_err(|error| {
        let problem = if cancel.load(Ordering::Relaxed) {
            ExtractionProblem::Cancelled
        } else if error.get_ref().is_some_and(|e| e.is::<zone::MarkError>()) {
            ExtractionProblem::Zone
        } else {
            match error.kind() {
                io::ErrorKind::FileTooLarge => ExtractionProblem::Limit,
                io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => {
                    ExtractionProblem::InvalidArchive
                }
                _ => ExtractionProblem::Io,
            }
        };
        log::debug!(
            "Archive extraction stopped: {problem:?}, completed={}",
            budget.completed
        );
        ExtractionFailure {
            problem,
            completed: budget.completed,
        }
    })
}

struct Job<'a> {
    output: OutputTree,
    budget: &'a mut Budget,
    progress: &'a SharedExtractionProgress,
    cancel: &'a AtomicBool,
    zone: Option<Zone>,
}

impl Job<'_> {
    fn extract(&mut self, path: &Path, paths: &[&str]) -> io::Result<()> {
        self.extract_selection(path, Selection::new(paths))
    }

    fn extract_selection(&mut self, path: &Path, mut selection: Selection) -> io::Result<()> {
        check_cancel(self.cancel)?;
        let previous = self.budget.completed;
        let directories_left = self.budget.directories_left;
        if let Ok(mut state) = self.progress.lock() {
            *state = Some(ExtractionProgress {
                archive_name: path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                current_file: String::new(),
                extracted: previous,
                total: 0,
            });
        }

        // Retain an open source across the origin check and the entire read.
        let file = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(path)?;
        self.zone = Zone::read(&file).map_err(zone::mark_error)?;
        match format(path) {
            Some("zip") => zip_archive::extract(self, file, &mut selection)?,
            Some("7z") => seven_zip::extract(self, file, &mut selection)?,
            Some("rar") => rar::extract(self, &file, &mut selection)?,
            Some(ext) => tar_archive::extract(self, file, ext, &mut selection)?,
            None => return Err(io::ErrorKind::Unsupported.into()),
        }
        if self.budget.completed == previous && self.budget.directories_left == directories_left {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "No selected entries",
            ));
        }
        Ok(())
    }

    fn directory(&mut self, relative: &Path) -> io::Result<()> {
        check_cancel(self.cancel)?;
        if self.budget.directories_left == 0 {
            return Err(limit_exceeded());
        }
        self.output.descend(relative, self.cancel)?;
        self.budget.directories_left -= 1;
        Ok(())
    }

    fn set_total(&self, matching: usize) -> io::Result<()> {
        if matching > self.budget.files_left {
            return Err(limit_exceeded());
        }
        if let Ok(mut state) = self.progress.lock() {
            if let Some(progress) = state.as_mut() {
                progress.total = self.budget.completed + matching;
            }
        }
        Ok(())
    }

    fn copy(&mut self, relative: &Path, size: u64, reader: &mut dyn Read) -> io::Result<()> {
        let cancel = self.cancel;
        self.write(relative, size, |writer| {
            limits::copy(reader, writer, cancel)
        })
    }

    fn write(
        &mut self,
        relative: &Path,
        size: u64,
        produce: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        check_cancel(self.cancel)?;
        self.budget.check_output(size)?;
        let (pending, name) = self.output.create(relative, self.zone, self.cancel)?;
        {
            // Coalesce writes without increasing the 64 KiB cancellation
            // interval in the copy loop. Only one entry is active at a time.
            let capacity = size.min(1 << 20) as usize;
            let mut writer = EntryWriter {
                inner: BufWriter::with_capacity(capacity, pending.file()),
                cancel: self.cancel,
                remaining: size,
            };
            let result = produce(&mut writer).and_then(|()| writer.finish());
            // On cancellation or failure, don't let Drop write the remaining
            // buffer to a file that is about to be discarded.
            let _ = writer.inner.into_parts();
            result?;
        }
        check_cancel(self.cancel)?;
        pending.complete();
        self.budget.files_left -= 1;
        self.budget.bytes_left -= size;
        self.budget.completed += 1;
        if let Ok(mut state) = self.progress.lock() {
            if let Some(progress) = state.as_mut() {
                progress.current_file = name.to_string_lossy().into_owned();
                progress.extracted = self.budget.completed;
            }
        }
        Ok(())
    }
}
