mod entry;

use crate::{
    check_cancel,
    directories::{Merge, Source},
    target::Target,
    Progress,
};
use entry::Pending;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) struct File {
    pub merges: Option<Arc<Merge>>,
    pub source_parent: Option<Arc<Source>>,
    pub move_source: Option<crate::replacement::Snapshot>,
    pub replacement: Option<crate::replacement::Snapshot>,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
}

pub(crate) struct ReportPaths {
    roots: HashMap<PathBuf, PathBuf>,
    destination: (PathBuf, PathBuf),
}

// Keep submitted aliases in results, including failures inside a mounted folder.
impl ReportPaths {
    pub fn source(&self, path: &Path) -> PathBuf {
        for root in path.ancestors() {
            if let Some(submitted) = self.roots.get(root) {
                let relative = path.strip_prefix(root).expect("Matched source ancestor");
                return if relative.as_os_str().is_empty() {
                    submitted.clone()
                } else {
                    submitted.join(relative)
                };
            }
        }
        path.to_owned()
    }

    pub fn destination(&self, path: &Path) -> PathBuf {
        let (resolved, submitted) = &self.destination;
        path.strip_prefix(resolved)
            .map(|relative| submitted.join(relative))
            .unwrap_or_else(|_| path.to_owned())
    }
}

pub(crate) struct Directory {
    pub source: Option<Arc<Source>>,
    pub destination: PathBuf,
    pub root: bool,
    pub merge: bool,
    pub merges: Option<Arc<Merge>>,
}

pub(crate) struct Plan {
    pub report: ReportPaths,
    pub replaced_roots: Vec<PathBuf>,
    pub move_directories: Vec<crate::moving::source::Directory>,
    pub files: Vec<File>,
    pub directories: Vec<Directory>,
    pub bytes: u64,
}

pub(crate) fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

/// Check ancestors before canonicalization, which otherwise hides links.
pub(crate) fn check_path(path: &Path) -> io::Result<()> {
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        if is_link(&fs::symlink_metadata(ancestor)?) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "Links and reparse points are not supported",
            ));
        }
    }
    Ok(())
}

pub(crate) fn require_absent(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Copy destination already exists",
        )),
    }
}

// Count only source_metadata calls. Ancestor checks, identity captures,
// destination probes and independent worker checks are outside this counter.
#[cfg(test)]
thread_local! {
    pub(crate) static SOURCE_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn source_metadata(path: &Path, listed: Option<fs::FileType>) -> io::Result<fs::Metadata> {
    #[cfg(test)]
    SOURCE_LOOKUPS.set(SOURCE_LOOKUPS.get() + 1);
    // An NTFS listing can retain stale size and mtime after a write through
    // another hard link. Establish the baseline by path before any decision.
    let metadata = fs::symlink_metadata(path)?;
    let current = entry::checked_type(&metadata)?;
    if listed.is_some_and(|kind| kind.is_dir() != current.is_dir()) {
        return Err(io::Error::other("Source type changed during preflight"));
    }
    Ok(metadata)
}

pub(crate) fn build(
    sources: &[PathBuf],
    destination: &Path,
    progress: &Progress,
) -> io::Result<Plan> {
    build_with(
        sources,
        destination,
        progress,
        crate::path_resolution::resolve,
    )
}

pub(crate) fn build_with(
    sources: &[PathBuf],
    destination: &Path,
    progress: &Progress,
    resolve: impl Fn(&Path) -> io::Result<crate::path_resolution::Resolved>,
) -> io::Result<Plan> {
    build_impl(sources, destination, progress, resolve, false, false)
}

pub(crate) fn build_interactive(
    sources: &[PathBuf],
    destination: &Path,
    progress: &Progress,
) -> io::Result<Plan> {
    build_impl(
        sources,
        destination,
        progress,
        crate::path_resolution::resolve,
        true,
        false,
    )
}

pub(crate) fn build_move(
    sources: &[PathBuf],
    destination: &Path,
    progress: &Progress,
) -> io::Result<Plan> {
    build_impl(
        sources,
        destination,
        progress,
        crate::path_resolution::resolve,
        true,
        true,
    )
}

fn build_impl(
    sources: &[PathBuf],
    destination: &Path,
    progress: &Progress,
    resolve: impl Fn(&Path) -> io::Result<crate::path_resolution::Resolved>,
    interactive: bool,
    moving: bool,
) -> io::Result<Plan> {
    check_cancel(progress)?;
    if sources.is_empty() {
        return Err(io::Error::other("No copy sources"));
    }
    let fail = |error| progress.fail_at(destination, error);
    check_path(destination).map_err(fail)?;
    let reported_destination = destination.to_owned();
    let destination = resolve(destination).map_err(|error| {
        fail(io::Error::new(
            error.kind(),
            format!("Destination path resolution failed: {error}"),
        ))
    })?;
    let destination_virtual = destination.virtual_volume;
    let destination = destination.path;
    if !destination.is_dir() {
        return Err(fail(io::Error::other("Destination must be a directory")));
    }
    let mut plan = Plan {
        report: ReportPaths {
            roots: HashMap::new(),
            destination: (destination.clone(), reported_destination),
        },
        replaced_roots: Vec::new(),
        move_directories: Vec::new(),
        files: Vec::new(),
        directories: Vec::new(),
        bytes: 0,
    };
    let mut names = HashSet::new();
    let mut stack = Vec::new();
    for source in sources {
        check_cancel(progress)?;
        let fail = |error| progress.fail_at(source, error);
        check_path(source).map_err(fail)?;
        let resolved = resolve(source).map_err(|error| {
            fail(io::Error::new(
                error.kind(),
                format!("Source path resolution failed: {error}"),
            ))
        })?;
        if moving || resolved.virtual_volume {
            plan.report
                .roots
                .insert(resolved.path.clone(), source.clone());
        }
        let source = resolved.path;
        let name = source
            .file_name()
            .ok_or_else(|| fail(io::Error::other("Cannot copy a volume root")))?;
        // Windows targets are normally case insensitive. Reject ambiguous
        // top-level names even on case-sensitive directories.
        if !interactive && !names.insert(name.to_string_lossy().to_lowercase()) {
            return Err(fail(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Duplicate copy targets",
            )));
        }
        if destination.starts_with(&source)
            || ((resolved.virtual_volume || destination_virtual)
                && crate::path_resolution::contains_directory(&source, &destination)
                    .map_err(fail)?)
        {
            return Err(fail(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Cannot copy a directory into itself",
            )));
        }
        let target = destination.join(name);
        if !interactive {
            require_absent(&target).map_err(fail)?;
        }
        stack.push(Pending::Root(source, target));
    }
    stack.reverse();
    let mut reserved = HashSet::new();
    while let Some(pending) = stack.pop() {
        check_cancel(progress)?;
        let (source, destination, parent, listed) = pending.paths(&plan.directories);
        let parent = parent.map(|index| &plan.directories[index]);
        let root = parent.is_none();
        let source_parent = parent.and_then(|directory| directory.source.as_ref());
        let mut merges = parent.and_then(|directory| directory.merges.clone());
        let fail = |error| progress.fail_at(&plan.report.source(&source), error);
        let metadata = source_metadata(&source, listed).map_err(fail)?;
        let directory = metadata.is_dir();
        if directory {
            progress.telemetry.record_examined_directory();
        } else if metadata.is_file() {
            progress.telemetry.record_examined_file(metadata.len());
        }
        let move_source = if moving && metadata.is_file() {
            Some(crate::replacement::Snapshot::capture(&source).map_err(fail)?)
        } else {
            None
        };
        let move_directory = if moving && directory {
            Some(crate::moving::source::Directory::capture(&source, &destination).map_err(fail)?)
        } else {
            None
        };
        // Capture even an uncontested directory before any later decision can
        // replace it. Moves already need this identity for source removal.
        let source_id = if let Some(expected) = &move_directory {
            Some(expected.identity)
        } else if cfg!(windows) && interactive && directory {
            Some(crate::target::directory_identity(&source).map_err(fail)?)
        } else {
            None
        };
        let target = if interactive {
            crate::target::choose(
                &source,
                &destination,
                directory,
                &reserved,
                &plan.report,
                progress,
            )
            .map_err(fail)?
        } else {
            Target::Absent
        };
        let confirmed = matches!(target, Target::Merge(_) | Target::KeepBoth(_));
        let (destination, replacement, merge) = match target {
            Target::Skip => continue,
            Target::Absent => (destination, None, false),
            Target::KeepBoth(path) => (path, None, false),
            Target::Merge(target_id) => {
                merges = Some(Arc::new(Merge::new(merges, root, &destination, target_id)));
                (destination, None, true)
            }
            Target::Replace(path, snapshot) => {
                if root {
                    plan.replaced_roots.push(if moving {
                        plan.report.destination(&path)
                    } else {
                        path.clone()
                    });
                }
                (path, Some(snapshot), false)
            }
        };
        reserved.insert(crate::target::key(&destination));
        if directory {
            let guard = interactive.then(|| {
                Arc::new(Source::new(
                    source_parent.cloned(),
                    &source,
                    source_id,
                    confirmed,
                ))
            });
            // Hold the confirmed path through enumeration, never across a prompt.
            let _pins = guard
                .as_ref()
                .filter(|_| confirmed)
                .map(|guard| guard.pin())
                .transpose()
                .map_err(fail)?;
            if let Some(mut directory) = move_directory {
                directory.destination = destination.clone();
                directory.parent = source_parent.cloned();
                directory.merges = merges.clone();
                plan.move_directories.push(directory);
            }
            let index = plan.directories.len();
            plan.directories.push(Directory {
                source: guard,
                destination,
                root,
                merge,
                merges,
            });
            entry::enqueue_children(&mut stack, source, index, &plan.report, progress)?;
        } else if metadata.is_file() {
            plan.bytes = plan
                .bytes
                .checked_add(metadata.len())
                .ok_or_else(|| fail(io::Error::other("Copy size overflow")))?;
            plan.files.push(File {
                merges,
                // Ordinary copies need the directory check only during preparation.
                source_parent: source_parent.filter(|p| moving || p.pin_on_copy).cloned(),
                move_source,
                replacement,
                source,
                destination,
                size: metadata.len(),
                modified: metadata.modified().ok(),
            });
        } else {
            return Err(fail(io::Error::new(
                io::ErrorKind::Unsupported,
                "Not a regular file",
            )));
        }
    }
    Ok(plan)
}
