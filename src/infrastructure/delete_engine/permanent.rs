//! Permanent deletion, with cancellation between filesystem calls. Items are
//! removed on several threads on solid-state drives (see `tree`). Folder
//! handles deny rename/delete while their contents are removed. Reparse points
//! are removed as entries, never descended into.
mod tree;

use crate::infrastructure::copy_engine::CopyOperation;
use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tree::{Context, Folder};
use windows::Win32::Storage::FileSystem::{
    FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_TRAVERSE,
};

/// Selected items handled by one task, when they are files.
const ROOT_BATCH: usize = 64;

/// A pinned folder above selected items, or why it could not be pinned.
type Pinned = Result<File, (io::ErrorKind, String)>;

/// Keep the handles alive while accessing the paths they protect.
pub(crate) type FolderPins = HashMap<PathBuf, Pinned>;

/// Deletes each of `paths` (none inside another) and returns each one's
/// result, in order: `Interrupted` for what a cancellation left.
pub(crate) fn delete_all(
    paths: &[PathBuf],
    operation: &CopyOperation,
    removed: &super::RemovalObserver,
) -> Vec<io::Result<()>> {
    let ctx = Context {
        operation,
        removed,
        results: paths.iter().map(|_| Mutex::new(None)).collect(),
    };
    // Every ancestor stays pinned until the end, so none can be swapped for a
    // link while items under it are removed. Each folder is pinned once.
    let mut ancestors = FolderPins::new();
    let mut work = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        let parent = path.parent().unwrap_or(Path::new(""));
        match pin_ancestors(parent, &mut ancestors) {
            Ok(()) => work.push(index),
            Err(error) => ctx.fail_root(index, error),
        }
    }
    match rayon::ThreadPoolBuilder::new()
        .num_threads(deleter_count(paths))
        .build()
    {
        Ok(pool) => pool.scope(|scope| {
            for chunk in work.chunks(ROOT_BATCH) {
                let ctx = &ctx;
                scope.spawn(move |scope| {
                    for &index in chunk {
                        if ctx.cancelled() {
                            return;
                        }
                        start(scope, &paths[index], index, ctx);
                    }
                });
            }
        }),
        Err(error) => {
            for index in work {
                ctx.fail_root(index, io::Error::other(error.to_string()));
            }
        }
    }
    drop(ancestors);
    let cancelled = ctx.cancelled();
    ctx.results
        .into_iter()
        .zip(paths)
        .map(
            |(slot, path)| match slot.into_inner().unwrap_or_else(|e| e.into_inner()) {
                Some(error) => Err(error),
                None if cancelled && std::fs::symlink_metadata(path).is_ok() => {
                    Err(io::ErrorKind::Interrupted.into())
                }
                None => Ok(()),
            },
        )
        .collect()
}

/// A selected folder becomes a task of its own; anything else is removed here.
fn start<'s>(scope: &rayon::Scope<'s>, path: &Path, index: usize, ctx: &'s Context<'s>) {
    match tree::open_entry(path) {
        Ok((pin, metadata)) if tree::is_plain_folder(metadata.file_attributes()) => {
            let folder = Folder::root(path.to_path_buf(), pin, index);
            scope.spawn(move |scope| tree::empty(scope, folder, ctx));
        }
        Ok((pin, metadata)) => {
            drop(pin);
            ctx.progress().set_current(Some(path));
            tree::remove_entry(path, metadata.file_attributes(), Some(index), ctx);
        }
        Err(error) => ctx.fail_root(index, error),
    }
}

/// Pins `parent` and every folder above it, top-down, reusing the pins of
/// earlier items. Refuses a link among them.
pub(crate) fn pin_ancestors(parent: &Path, pinned: &mut FolderPins) -> io::Result<()> {
    pin_ancestors_with(parent, pinned, FILE_TRAVERSE)
}

/// Readers that reopen a known file by name keep their own pins. On NTFS
/// opening for listing can be much faster than requesting traversal alone.
pub(crate) fn pin_read_ancestors(parent: &Path) -> io::Result<FolderPins> {
    let mut pins = FolderPins::new();
    pin_ancestors_with(parent, &mut pins, FILE_LIST_DIRECTORY)?;
    Ok(pins)
}

fn pin_ancestors_with(
    parent: &Path,
    pinned: &mut FolderPins,
    preferred: FILE_ACCESS_RIGHTS,
) -> io::Result<()> {
    if matches!(pinned.get(parent), Some(Ok(_))) {
        return Ok(());
    }
    let mut ancestors: Vec<_> = parent
        .ancestors()
        .filter(|ancestor| !ancestor.as_os_str().is_empty())
        .collect();
    ancestors.reverse();
    for ancestor in ancestors {
        let pin = pinned.entry(ancestor.to_path_buf()).or_insert_with(|| {
            pin_folder(ancestor, preferred).map_err(|error| (error.kind(), error.to_string()))
        });
        if let Err((kind, text)) = pin {
            return Err(io::Error::new(*kind, text.clone()));
        }
    }
    Ok(())
}

fn retry_with_traverse(access: FILE_ACCESS_RIGHTS, error: &io::Error) -> bool {
    use windows::Win32::Foundation::ERROR_UNEXP_NET_ERR;

    // On SMB a listing denial can surface as a network error when querying
    // metadata on the new handle. Retry the full open and metadata check once.
    access == FILE_LIST_DIRECTORY
        && (error.kind() == io::ErrorKind::PermissionDenied
            || error.raw_os_error() == Some(ERROR_UNEXP_NET_ERR.0 as i32))
}

fn pin_folder(folder: &Path, access: FILE_ACCESS_RIGHTS) -> io::Result<File> {
    // Both rights enforce delete sharing. A known file can be readable
    // even when its parent denies directory listing.
    let (pin, metadata) = match tree::open_entry_with_access(folder, access.0) {
        Err(e) if retry_with_traverse(access, &e) => {
            tree::open_entry_with_access(folder, FILE_TRAVERSE.0)?
        }
        result => result?,
    };
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Reparse ancestor refused",
        ));
    }
    Ok(pin)
}

/// Deleters for this selection. Only local drives without seek penalty were
/// measured (see `PARALLEL_DELETERS`); any other drive in the selection, a
/// network location included, keeps the single deleter it always had.
fn deleter_count(paths: &[PathBuf]) -> usize {
    #[cfg(test)]
    if let Some(threads) = benchmark::THREADS.get() {
        return threads;
    }
    let mut drives = paths.iter().map(|path| on_local_solid_state(path));
    let parallel = drives.next().unwrap_or(false) && drives.all(|measured| measured);
    if !parallel {
        return 1;
    }
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    cores.min(PARALLEL_DELETERS)
}

/// A drive-letter path on a fixed local, non-virtual drive that reports no
/// seek penalty.
/// The SSD probe alone answers "yes" for places it cannot probe, such as
/// network shares, so the drive type is checked first.
pub(crate) fn on_local_solid_state(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    const DRIVE_FIXED: u32 = 3;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    // GetDriveTypeW expects the plain root even for verbatim paths.
    let root_path = format!("{}:\\", char::from(letter));
    let root: Vec<u16> = root_path.encode_utf16().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated root path.
    let kind = unsafe {
        windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(root.as_ptr()))
    };
    // Virtual drives (Cryptomator/WinFsp) stay sequential whatever disk backs
    // them: their user-mode driver is known to fail under parallel I/O.
    kind == DRIVE_FIXED
        && crate::infrastructure::io_priority::confirmed_physical_ssd(char::from(letter))
}

/// Measured with the `benchmark` test on an NVMe drive, 20,000 files in 40
/// folders: 1 thread 14 s, 2 threads 6 s, 4 threads 2.9 s, 8 threads 2.0 s,
/// 16 threads 1.9 s. Before this module: 24 s.
const PARALLEL_DELETERS: usize = 8;

/// [`delete_all`] for one item.
pub(crate) fn delete_with_observer(
    path: &Path,
    operation: &CopyOperation,
    removed: &super::RemovalObserver,
) -> io::Result<()> {
    delete_all(&[path.to_path_buf()], operation, removed)
        .pop()
        .expect("one result")
}

#[cfg(test)]
fn delete(path: &Path, operation: &CopyOperation) -> io::Result<()> {
    delete_with_observer(
        path,
        operation,
        &(std::sync::Arc::new(|_: &Path| {}) as super::RemovalObserver),
    )
}

#[cfg(test)]
mod benchmark;
#[cfg(test)]
mod tests;
