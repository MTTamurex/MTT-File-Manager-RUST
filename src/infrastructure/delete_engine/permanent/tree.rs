//! Removes many items at once on a few threads: the files of every folder in
//! batches, each subfolder as its own task, and each folder once everything
//! in it is gone. A folder is pinned (no rename, no delete) when its task
//! starts and stays so until then, and its pin keeps its parent's alive, so no
//! path in use can be swapped for a link. Entries are removed by name without following links: a file link
//! goes as a file, a folder link or junction as an empty folder.
use crate::infrastructure::copy_engine::CopyOperation;
use crate::infrastructure::delete_engine::RemovalObserver;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

/// Files removed by one task before it hands the rest of a folder to others.
const BATCH: usize = 64;

/// Shared by every task of one deletion.
pub(super) struct Context<'a> {
    pub(super) operation: &'a CopyOperation,
    pub(super) removed: &'a RemovalObserver,
    /// The outcome of each selected item, by its index.
    pub(super) results: Vec<Mutex<Option<io::Error>>>,
}

impl Context<'_> {
    pub(super) fn cancelled(&self) -> bool {
        self.operation.progress.is_cancelled()
    }

    pub(super) fn progress(&self) -> &crate::infrastructure::delete_engine::DeleteProgress {
        self.operation
            .deletion
            .as_ref()
            .expect("deletion operation")
    }

    fn removed(&self, path: &Path) {
        self.progress().removed();
        (self.removed)(path);
    }

    /// A selected item's own failure is its result; anything below it only
    /// counts as a failure, as its folder then cannot be removed either.
    fn fail(&self, root: Option<usize>, error: io::Error) {
        match root {
            Some(index) => self.fail_root(index, error),
            None => self.progress().failed(),
        }
    }

    /// The first failure of a selected item is its result.
    pub(super) fn fail_root(&self, index: usize, error: io::Error) {
        let mut slot = self.results[index]
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        slot.get_or_insert(error);
    }
}

/// A folder being emptied.
pub(super) struct Folder {
    path: PathBuf,
    /// Released just before the folder itself is removed.
    pin: Mutex<Option<File>>,
    parent: Option<Arc<Folder>>,
    /// Index of the selected item this folder is, for a selected folder.
    root: Option<usize>,
    /// Tasks still at work inside: its listing, file batches, subfolders.
    pending: AtomicUsize,
    /// Its listing failed: it is left in place.
    keep: AtomicBool,
}

impl Folder {
    pub(super) fn root(path: PathBuf, pin: File, index: usize) -> Arc<Self> {
        Self::new(path, pin, None, Some(index))
    }

    fn new(path: PathBuf, pin: File, parent: Option<Arc<Self>>, root: Option<usize>) -> Arc<Self> {
        Arc::new(Self {
            path,
            pin: Mutex::new(Some(pin)),
            parent,
            root,
            pending: AtomicUsize::new(1),
            keep: AtomicBool::new(false),
        })
    }
}

/// An entry of a folder, opened without following it.
pub(super) fn open_entry(path: &Path) -> io::Result<(File, Metadata)> {
    open_entry_with_access(path, 0)
}

pub(super) fn open_entry_with_access(path: &Path, access: u32) -> io::Result<(File, Metadata)> {
    let pin = OpenOptions::new()
        .access_mode(access)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let metadata = pin.metadata()?;
    Ok((pin, metadata))
}

/// A real folder, as opposed to a file, a file link, a folder link or a junction.
pub(super) fn is_plain_folder(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
}

/// Removes one entry that is not a real folder; `root` names a selected item.
pub(super) fn remove_entry(path: &Path, attributes: u32, root: Option<usize>, ctx: &Context) {
    let result = if attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    };
    match result {
        Ok(()) => ctx.removed(path),
        Err(error) => ctx.fail(root, error),
    }
}

/// Lists `folder`, removing its files and starting a task per subfolder.
pub(super) fn empty<'s>(scope: &rayon::Scope<'s>, folder: Arc<Folder>, ctx: &'s Context<'s>) {
    if !ctx.cancelled() {
        ctx.progress().set_current(Some(&folder.path));
        match fs::read_dir(&folder.path) {
            Ok(entries) => {
                let mut batch = Vec::with_capacity(BATCH);
                for entry in entries {
                    if ctx.cancelled() {
                        break;
                    }
                    // The listing itself gives the attributes: no extra open per file.
                    let entry = entry.and_then(|entry| Ok((entry.path(), entry.metadata()?)));
                    match entry {
                        Ok((path, metadata)) if is_plain_folder(metadata.file_attributes()) => {
                            descend(scope, &folder, path, ctx);
                        }
                        Ok((path, metadata)) => {
                            batch.push((path, metadata.file_attributes()));
                            if batch.len() == BATCH {
                                let full = std::mem::replace(&mut batch, Vec::with_capacity(BATCH));
                                folder.pending.fetch_add(1, Ordering::AcqRel);
                                let folder = folder.clone();
                                scope.spawn(move |_| remove_batch(full, folder, ctx));
                            }
                        }
                        Err(error) => ctx.fail(None, error),
                    }
                }
                remove_files(&batch, ctx);
            }
            Err(error) => {
                folder.keep.store(true, Ordering::Relaxed);
                ctx.fail(folder.root, error);
            }
        }
    }
    finish(folder, ctx);
}

fn remove_batch(batch: Vec<(PathBuf, u32)>, folder: Arc<Folder>, ctx: &Context) {
    remove_files(&batch, ctx);
    finish(folder, ctx);
}

fn remove_files(batch: &[(PathBuf, u32)], ctx: &Context) {
    for (path, attributes) in batch {
        if ctx.cancelled() {
            return;
        }
        remove_entry(path, *attributes, None, ctx);
    }
}

/// Each subfolder becomes a task of its parent.
fn descend<'s>(
    scope: &rayon::Scope<'s>,
    parent: &Arc<Folder>,
    path: PathBuf,
    ctx: &'s Context<'s>,
) {
    parent.pending.fetch_add(1, Ordering::AcqRel);
    let parent = parent.clone();
    scope.spawn(move |scope| visit(scope, parent, path, ctx));
}

/// A subfolder is opened (and so pinned) only when its turn comes, so a wide
/// folder does not hold a handle per subfolder; one that turned into a link
/// since it was listed is removed as one. Its own completion ends this task.
fn visit<'s>(scope: &rayon::Scope<'s>, parent: Arc<Folder>, path: PathBuf, ctx: &'s Context<'s>) {
    if !ctx.cancelled() {
        match open_entry(&path) {
            Ok((pin, metadata)) if is_plain_folder(metadata.file_attributes()) => {
                let child = Folder::new(path, pin, Some(parent), None);
                return empty(scope, child, ctx);
            }
            Ok((pin, metadata)) => {
                drop(pin);
                remove_entry(&path, metadata.file_attributes(), None, ctx);
            }
            Err(error) => ctx.fail(None, error),
        }
    }
    finish(parent, ctx);
}

/// Ends one task in `folder`. The last one removes the folder (unless the
/// deletion was cancelled or its listing failed) and ends a task in its parent.
fn finish(folder: Arc<Folder>, ctx: &Context) {
    if folder.pending.fetch_sub(1, Ordering::AcqRel) != 1 || ctx.cancelled() {
        return;
    }
    if !folder.keep.load(Ordering::Relaxed) {
        drop(folder.pin.lock().unwrap_or_else(|e| e.into_inner()).take());
        ctx.progress().set_current(Some(&folder.path));
        match fs::remove_dir(&folder.path) {
            Ok(()) => ctx.removed(&folder.path),
            Err(error) => ctx.fail(folder.root, error),
        }
    }
    if let Some(parent) = &folder.parent {
        finish(parent.clone(), ctx);
    }
}
