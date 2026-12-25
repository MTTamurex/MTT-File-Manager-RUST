//! Best-effort, per-file diagnostics for cleanup sharing violations.
//! Only the file identity and detection time are sampled on the cleanup
//! worker. The expensive process query runs on a separate thread.

mod sharing;
use sharing::still_locked;
pub(crate) use sharing::{before_unlink, open_for_cleanup};

use super::{relative_file, shell_operations::item_identity_from_handle, OwnedHandle};
use crate::domain::cleanup::CleanupFileUsers;
use crate::infrastructure::cleanup_rules::valid_cleanup_root;
use crate::infrastructure::cleanup_scan::is_reparse_point;
use std::collections::BTreeSet;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, OnceLock, Weak};
use windows::core::PWSTR;
use windows::Wdk::Storage::FileSystem::{
    FileProcessIdsUsingFileInformation, NtQueryInformationFile,
};
use windows::Win32::Foundation::{
    ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, ERROR_USER_MAPPED_FILE, FILETIME, HANDLE,
    STATUS_SUCCESS, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;

pub(crate) fn is_lock_error(code: u32) -> bool {
    matches!(
        WIN32_ERROR(code),
        ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_USER_MAPPED_FILE
    )
}

struct Request {
    path: PathBuf,
    users: Weak<CleanupFileUsers>,
}

// Two screens of rows. A burst of failures must never leave minutes of
// background work ahead of a newly visible item or another cleanup.
const MAX_QUEUED: usize = 6;

fn queue() -> &'static SyncSender<Request> {
    static QUEUE: OnceLock<SyncSender<Request>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (sender, receiver) = sync_channel::<Request>(MAX_QUEUED);
        let _ = crate::spawn_named("cleanup-file-users", move || {
            for request in receiver {
                if let Some(users) = request.users.upgrade() {
                    let _ = users.programs.set(programs(&request.path, &users));
                }
            }
        });
        sender
    })
}

pub(crate) fn observe(path: &Path) -> Option<Arc<CleanupFileUsers>> {
    let users = snapshot(path)?;
    request(path, &users);
    Some(users)
}

fn snapshot(path: &Path) -> Option<Arc<CleanupFileUsers>> {
    let detected_at_filetime = ticks(unsafe { GetSystemTimePreciseAsFileTime() });
    let identity = item_identity_from_handle(&open_file(path)?).ok()?;
    if matches!(identity.file_index, 0 | u128::MAX) {
        return None;
    }
    Some(Arc::new(CleanupFileUsers::new(
        identity,
        detected_at_filetime,
    )))
}

/// Try immediately at detection. The panel retries only visible rows that
/// didn't fit. No filesystem or process calls take place on the UI thread.
pub(crate) fn request(path: &Path, users: &Arc<CleanupFileUsers>) {
    enqueue(queue(), path, users);
}

fn enqueue(queue: &SyncSender<Request>, path: &Path, users: &Arc<CleanupFileUsers>) {
    if users.scheduled.swap(true, Ordering::Relaxed) {
        return;
    }
    let task = Request {
        path: path.to_owned(),
        users: Arc::downgrade(users),
    };
    match queue.try_send(task) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => users.scheduled.store(false, Ordering::Relaxed),
        Err(TrySendError::Disconnected(_)) => {
            let _ = users.programs.set(None);
        }
    }
}

/// Walk one component at a time relative to an open directory, sharing
/// deletion throughout. No ancestor handle survives this function.
fn open_file(path: &Path) -> Option<File> {
    if !valid_cleanup_root(path)
        || !matches!(path.components().next(), Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    {
        return None;
    }
    let mut parts = path.components();
    let root: PathBuf = parts.by_ref().take(2).collect();
    let mut file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(root)
        .ok()?;
    for part in parts {
        let parent = file.metadata().ok()?;
        if !parent.is_dir() || is_reparse_point(&parent) {
            return None;
        }
        file = relative_file::inspect_entry(&file, part.as_os_str()).ok()?;
    }
    let metadata = file.metadata().ok()?;
    (metadata.is_file() && !is_reparse_point(&metadata)).then_some(file)
}

fn programs(path: &Path, users: &CleanupFileUsers) -> Option<String> {
    // Release the metadata handle before resolving any executable names.
    let ids = locked_file_processes(path, users)?;
    let names: BTreeSet<_> = ids
        .into_iter()
        .filter_map(|pid| program_name(pid, users.detected_at_filetime))
        .collect();
    (!names.is_empty()).then(|| names.into_iter().collect::<Vec<_>>().join(", "))
}

fn locked_file_processes(path: &Path, users: &CleanupFileUsers) -> Option<Vec<u32>> {
    let _query = sharing::Query::begin(users.identity);
    let file = open_file(path)?;
    if item_identity_from_handle(&file).ok()? != users.identity || !still_locked(&file) {
        return None;
    }
    let ids = process_ids(&file)?;
    // Windows lists all openers, including readers that share deletion.
    // Suppress a stale result if the conflict ended during the query.
    still_locked(&file).then_some(ids)
}

fn process_ids(file: &File) -> Option<Vec<u32>> {
    // FILE_PROCESS_IDS_USING_FILE_INFORMATION has a ULONG count followed by
    // pointer-sized IDs. Reject oversized or incomplete results.
    #[repr(C)]
    struct ProcessIds {
        count: u32,
        ids: [usize; 64],
    }
    let mut result = ProcessIds {
        count: 0,
        ids: [0; 64],
    };
    let mut io = IO_STATUS_BLOCK::default();
    // SAFETY: inspect_entry returns a synchronous handle. The aligned output
    // and status buffers are live until NtQueryInformationFile completes.
    let status = unsafe {
        NtQueryInformationFile(
            HANDLE(file.as_raw_handle()),
            &mut io,
            std::ptr::addr_of_mut!(result).cast(),
            size_of::<ProcessIds>() as u32,
            FileProcessIdsUsingFileInformation,
        )
    };
    let ids = result.ids.get(..result.count as usize)?;
    if status != STATUS_SUCCESS
        || io.Information < std::mem::offset_of!(ProcessIds, ids) + size_of_val(ids)
    {
        return None;
    }
    Some(
        ids.iter()
            .filter_map(|&id| u32::try_from(id).ok())
            .collect(),
    )
}

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

fn program_name(pid: u32, detected_at: u64) -> Option<String> {
    // SAFETY: request only query access; the same owned process handle is
    // used for both the start time and the executable name.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let process = OwnedHandle::new(process)?;
    let mut created = FILETIME::default();
    unsafe {
        GetProcessTimes(
            process.as_raw(),
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )
    }
    .ok()?;
    if ticks(created) > detected_at {
        return None;
    }
    let mut image = vec![0u16; 32_768];
    let mut len = image.len() as u32;
    // SAFETY: len describes the writable UTF-16 buffer.
    unsafe {
        QueryFullProcessImageNameW(
            process.as_raw(),
            PROCESS_NAME_FORMAT(0),
            PWSTR(image.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    let path = String::from_utf16_lossy(image.get(..len as usize)?);
    Some(Path::new(&path).file_name()?.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests;
