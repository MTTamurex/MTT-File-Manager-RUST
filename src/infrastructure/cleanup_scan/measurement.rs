//! The scan and the deletion worker inspect entries the same way. The age
//! limit is optional; checking the reviewed metadata is independent of it.

mod links;
pub(crate) use links::LinkChanges;

use super::walk::{Level, Scan};
use crate::infrastructure::cleanup_rules::valid_cleanup_name;
use crate::infrastructure::windows::file_in_use::is_lock_error;
use crate::infrastructure::windows::shell_operations::item_identity_from_handle;
use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
};

const MAX_MEASURE_DEPTH: usize = 16;

pub(crate) struct Measurement {
    pub size: u64,
    pub metadata_stamp: u64,
    pub entry: CheckedEntry,
}

#[derive(Debug)]
pub(crate) enum MeasureError {
    InUse,
    LockedChild(PathBuf),
    AccessDenied,
    Unverified,
}

impl From<io::Error> for MeasureError {
    fn from(error: io::Error) -> Self {
        match error.raw_os_error().map(|code| code as u32) {
            Some(code) if is_lock_error(code) => Self::InUse,
            _ if error.kind() == io::ErrorKind::PermissionDenied => Self::AccessDenied,
            _ => Self::Unverified,
        }
    }
}

pub(crate) fn is_reparse_point(metadata: &Metadata) -> bool {
    // Junctions need the raw attribute bit even when is_symlink() is false.
    metadata.file_type().is_symlink()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

/// A handle for exactly the object whose metadata was checked. Only the
/// current candidate is kept open between revalidation and removal.
pub(crate) struct CheckedEntry {
    pub handle: File,
    pub read_only: bool,
    pub size: u64,
    pub link_count: u32,
    pub children: Option<Vec<CheckedChild>>,
    basic: FILE_BASIC_INFO,
    stamp: u64,
}

/// A permanent removal visits these names only. Keeping a handle per file
/// would exhaust resources in large caches. Reopen each child under its
/// pinned parent and compare its own identity and metadata before use.
pub(crate) struct CheckedChild {
    pub name: OsString,
    stamp: u64,
    children: Option<Vec<CheckedChild>>,
}

impl CheckedChild {
    pub(crate) fn reopen(
        self,
        path: &Path,
        links: &LinkChanges,
    ) -> Result<CheckedEntry, MeasureError> {
        let mut entry = inspect_for_delete(path, self.children.is_some())?;
        if links.reviewed_stamp(entry.stamp) != self.stamp {
            return Err(MeasureError::Unverified);
        }
        entry.children = self.children;
        Ok(entry)
    }
}

impl CheckedEntry {
    pub(super) fn modified_unix(&self) -> u64 {
        unix_seconds(self.basic.LastWriteTime as u64)
    }

    pub(crate) fn check_unchanged(&self) -> Result<(), MeasureError> {
        let current = basic_info(&self.handle)?;
        // Access times may advance just from listing a folder.
        if current.ChangeTime != self.basic.ChangeTime || !same_attributes(&current, &self.basic) {
            return Err(MeasureError::Unverified);
        }
        Ok(())
    }
}

fn same_attributes(a: &FILE_BASIC_INFO, b: &FILE_BASIC_INFO) -> bool {
    a.LastWriteTime == b.LastWriteTime
        && a.CreationTime == b.CreationTime
        && a.FileAttributes == b.FileAttributes
}

pub(crate) fn measure_entry(
    path: &Path,
    metadata: &Metadata,
    cancelled: &dyn Fn() -> bool,
    cutoff_unix: Option<u64>,
) -> Result<Measurement, MeasureError> {
    measure_at_depth(path, metadata, cancelled, cutoff_unix, 0, Purpose::Verify)
}

/// The read-only scan and recycling need only the aggregate. Build a list
/// of children for one permanent removal during its final verification.
pub(crate) fn prepare_removal(
    path: &Path,
    metadata: &Metadata,
    cancelled: &dyn Fn() -> bool,
    cutoff_unix: Option<u64>,
    links: &LinkChanges,
) -> Result<Measurement, MeasureError> {
    measure_at_depth(
        path,
        metadata,
        cancelled,
        cutoff_unix,
        0,
        Purpose::Remove(links),
    )
}

#[derive(Clone, Copy)]
enum Purpose<'a> {
    Scan(Scan<'a>),
    Verify,
    Remove(&'a LinkChanges),
}

pub(super) fn scan_entry(
    scan: Scan<'_>,
    path: &Path,
    metadata: &Metadata,
    depth: usize,
) -> Result<Measurement, MeasureError> {
    measure_at_depth(
        path,
        metadata,
        &|| scan.job.cancel.load(std::sync::atomic::Ordering::Relaxed),
        scan.job.cutoff_unix,
        depth,
        Purpose::Scan(scan),
    )
}

pub(super) fn check_metadata(
    metadata: &Metadata,
    depth: usize,
    cutoff_unix: Option<u64>,
) -> Result<(), MeasureError> {
    if is_reparse_point(metadata) || (metadata.is_dir() && depth > MAX_MEASURE_DEPTH) {
        return Err(MeasureError::Unverified);
    }
    if cutoff_unix.is_some_and(|cutoff| {
        unix_seconds(metadata.last_write_time().max(metadata.creation_time())) >= cutoff
    }) {
        return Err(MeasureError::Unverified);
    }
    Ok(())
}

fn measure_at_depth(
    path: &Path,
    metadata: &Metadata,
    cancelled: &dyn Fn() -> bool,
    cutoff_unix: Option<u64>,
    depth: usize,
    purpose: Purpose<'_>,
) -> Result<Measurement, MeasureError> {
    // A folder is removed as a unit. An unreadable entry or a nested link
    // disqualifies the whole folder, even when age filtering is off.
    if cancelled() {
        return Err(MeasureError::Unverified);
    }
    if !matches!(purpose, Purpose::Scan(_)) {
        check_metadata(metadata, depth, cutoff_unix)?;
    }
    let name = path
        .file_name()
        .filter(|name| valid_cleanup_name(name))
        .ok_or(MeasureError::Unverified)?;
    // Windows directory enumeration can return cached timestamps.
    let mut inspected = inspect_for_delete(path, metadata.is_dir())?;
    // A newly extracted file can retain an old modification time. Apply
    // both dates to each entry, but display only the item's own write time.
    let activity = inspected
        .basic
        .LastWriteTime
        .max(inspected.basic.CreationTime);
    if cutoff_unix.is_some_and(|cutoff| unix_seconds(activity as u64) >= cutoff) {
        return Err(MeasureError::Unverified);
    }
    let mut stamp = DefaultHasher::new();
    let reviewed = match purpose {
        Purpose::Remove(links) => links.reviewed_stamp(inspected.stamp),
        _ => inspected.stamp,
    };
    reviewed.hash(&mut stamp);
    name.hash(&mut stamp);
    let mut size = inspected.size;
    if let Some(children) = &mut inspected.children {
        let mut stamps = Vec::new();
        let entries = std::fs::read_dir(path)?;
        let mut add = |bytes, child_stamp| {
            size = size.saturating_add(bytes);
            stamps.push(child_stamp);
        };
        if let Purpose::Scan(scan) = purpose {
            scan.visit(entries, Level::Children(depth + 1), |_, _, child| {
                add(child.size, child.metadata_stamp);
            })?;
        } else {
            for entry in entries {
                let entry = entry?;
                let child_path = entry.path();
                let child = measure_at_depth(
                    &child_path,
                    &entry.metadata()?,
                    cancelled,
                    cutoff_unix,
                    depth + 1,
                    purpose,
                )
                .map_err(|error| match error {
                    // Preserve the innermost conflict as it propagates up.
                    MeasureError::InUse => MeasureError::LockedChild(child_path),
                    other => other,
                })?;
                add(child.size, child.metadata_stamp);
                if let Purpose::Remove(links) = purpose {
                    children.push(CheckedChild {
                        name: entry.file_name(),
                        stamp: links.reviewed_stamp(child.entry.stamp),
                        children: child.entry.children,
                    });
                }
            }
        }
        inspected.check_unchanged()?;
        // Directory enumeration order is unspecified.
        stamps.sort_unstable();
        stamps.hash(&mut stamp);
    }
    Ok(Measurement {
        size,
        metadata_stamp: stamp.finish(),
        entry: inspected,
    })
}

fn unix_seconds(filetime: u64) -> u64 {
    // FILETIME counts 100 ns intervals since 1601.
    (filetime / 10_000_000).saturating_sub(11_644_473_600)
}

/// A different file can have identical length and creation/write times.
/// Read its volume, file ID and change time on the same non-following handle.
fn inspect_for_delete(path: &Path, is_dir: bool) -> Result<CheckedEntry, MeasureError> {
    // A writer may share DELETE while still producing the file. Refuse such
    // files even in any-age mode. Keep folders in place during enumeration.
    let file = File::options()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    inspect_open(file, is_dir)
}

fn inspect_open(file: File, is_dir: bool) -> Result<CheckedEntry, MeasureError> {
    let info = basic_info(&file)?;
    if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || (info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) != is_dir
    {
        return Err(MeasureError::Unverified);
    }
    // Read length and link count together, without reopening the path.
    let mut current = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the open handle and the output buffer live through the call.
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut current)
            .map_err(|_| MeasureError::Unverified)?;
    }
    let id = item_identity_from_handle(&file)?;
    let size = if is_dir {
        0
    } else {
        (u64::from(current.nFileSizeHigh) << 32) | u64::from(current.nFileSizeLow)
    };
    let mut stamp = DefaultHasher::new();
    id.volume_serial.hash(&mut stamp);
    id.file_index.hash(&mut stamp);
    info.CreationTime.hash(&mut stamp);
    info.LastWriteTime.hash(&mut stamp);
    info.ChangeTime.hash(&mut stamp);
    info.FileAttributes.hash(&mut stamp);
    current.nNumberOfLinks.hash(&mut stamp);
    size.hash(&mut stamp);
    Ok(CheckedEntry {
        handle: file,
        read_only: info.FileAttributes & FILE_ATTRIBUTE_READONLY.0 != 0,
        size,
        link_count: current.nNumberOfLinks,
        children: is_dir.then(Vec::new),
        basic: info,
        stamp: stamp.finish(),
    })
}

fn basic_info(file: &File) -> Result<FILE_BASIC_INFO, MeasureError> {
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: the handle stays open and the buffer has the size and alignment
    // required by FileBasicInfo.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileBasicInfo,
            std::ptr::addr_of_mut!(info).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
        .map_err(|_| MeasureError::Unverified)?;
    }
    Ok(info)
}
