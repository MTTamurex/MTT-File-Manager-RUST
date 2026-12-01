//! What part of a volume a pipe client may see.
//!
//! The index is built as LocalSystem and covers everything. Responses that
//! expose names or sizes of a subtree (Disk Analysis, folder sizes) must only
//! reveal directories the *client* can list, like Explorer would. Elevated
//! administrators see everything: they could read the MFT directly.
//!
//! Access is decided once per NTFS security id with `AccessCheck`; only
//! directories without a readable id are opened as the client.

mod descriptors;
mod prefetch;
mod security_ids;
mod token;
mod walk;
mod warm;

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

use crate::file_index::{IndexState, VolumeIndex};
use crate::volume_indices::VolumeIndexHandle;

pub(crate) use descriptors::cached_read_access;
pub(crate) use prefetch::prefetch;
pub(crate) use security_ids::{
    fill_pending as fill_security_ids, progress as security_id_progress,
};
pub(crate) use token::ClientToken;
pub(crate) use warm::preparing as scope_preparing;

const ROOT_FRN: u64 = 5;
/// Bounds how long a new directory created with an explicit restrictive ACL
/// can show its contents (ACL changes rebuild the scope at once).
const SCOPE_TTL: Duration = Duration::from_secs(60);
const MAX_CACHED_SCOPES: usize = 8;
const MAX_ANCESTOR_DEPTH: usize = 256;

/// Top-most directories the client cannot list. Their contents are hidden.
pub(crate) type RestrictedDirs = Arc<HashSet<u64>>;

#[derive(Clone)]
pub(crate) enum ClientScope {
    Full,
    Restricted(RestrictedDirs),
}

/// Where a directory stands for a client.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DirAccess {
    /// Listable; its subtree minus these directories may be shown.
    Visible(Option<RestrictedDirs>),
    /// The client cannot list it.
    Denied,
}

struct Entry {
    restricted: RestrictedDirs,
    journal_id: u64,
    acl_epoch: u64,
    built_at: Instant,
}

type Slot = Arc<Mutex<Option<Entry>>>;
/// (drive, logon session, sandbox class)
type SlotKey = (char, u64, u8);

fn cache() -> &'static Mutex<HashMap<SlotKey, Slot>> {
    static CACHE: OnceLock<Mutex<HashMap<SlotKey, Slot>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn slot_for(key: SlotKey) -> Slot {
    let mut cache = cache().lock().unwrap_or_else(|poison| poison.into_inner());
    if cache.len() >= MAX_CACHED_SCOPES && !cache.contains_key(&key) {
        // Idle slots only; a slot being built is held by its builder.
        let stale = cache
            .iter()
            .filter(|(_, slot)| Arc::strong_count(slot) == 1)
            .min_by_key(|(_, slot)| {
                slot.try_lock()
                    .ok()
                    .and_then(|entry| entry.as_ref().map(|entry| entry.built_at))
            })
            .map(|(key, _)| *key);
        if let Some(key) = stale {
            cache.remove(&key);
        }
    }
    cache.entry(key).or_default().clone()
}

/// Called with the client's token on the current thread.
fn can_list_live(path: &str) -> bool {
    let wide: Vec<u16> = OsStr::new(&format!(r"\\?\{path}"))
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    match unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    } {
        Ok(handle) => {
            unsafe {
                let _ = CloseHandle(handle);
            }
            true
        }
        // Stale or unusual paths are not evidence of a restriction.
        Err(error) => error.code() != E_ACCESSDENIED,
    }
}

/// Access per security id, decided once for the client. `None` entries
/// (unreadable descriptor or failed check) fall back to a live check.
fn decide_ids(
    client: &ClientToken,
    volume_serial: u32,
    dirs: &[walk::ScopeDir],
    ids: &[Option<u32>],
) -> HashMap<u32, Option<bool>> {
    let mut decisions = HashMap::new();
    for (dir, id) in dirs.iter().zip(ids) {
        let Some(id) = *id else { continue };
        decisions.entry(id).or_insert_with(|| {
            descriptors::descriptor(volume_serial, id, &dir.path)
                .and_then(|descriptor| descriptors::can_list(&descriptor, client.handle()))
        });
    }
    decisions
}

/// Collect the directories under `root_frn` and decide which ones the
/// client cannot list.
fn walk_as(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
    root_frn: u64,
    root_path: &str,
) -> HashSet<u64> {
    // Ids still missing (first request after start) are read now.
    fill_security_ids(drive, handle, None, true, || false);
    let (dirs, ids, volume_serial) = {
        let vol = handle.read();
        let dirs = walk::collect_dirs(&vol, root_frn, root_path);
        let ids: Vec<Option<u32>> = dirs
            .iter()
            .map(|dir| vol.dir_security_ids.get(&dir.frn).copied())
            .collect();
        (dirs, ids, vol.volume_serial)
    };
    let decisions = decide_ids(client, volume_serial, &dirs, &ids);
    let live_checks = std::sync::atomic::AtomicUsize::new(0);
    let restricted = walk::build_restricted(
        &dirs,
        |i| match ids[i].and_then(|id| decisions.get(&id).copied().flatten()) {
            Some(allowed) => allowed,
            None => {
                live_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                can_list_live(&dirs[i].path)
            }
        },
        |work| match client.run_as(work) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("[SCOPE] {error}");
                false
            }
        },
    );
    eprintln!(
        "[SCOPE] {drive}:\\ access scope dirs={} security_ids={} live_checks={} restricted={}",
        dirs.len(),
        decisions.len(),
        live_checks.into_inner(),
        restricted.len()
    );
    restricted
}

fn build(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
) -> Result<Entry, &'static str> {
    let started = Instant::now();
    let (journal_id, acl_epoch) = {
        let vol = handle.read();
        if !matches!(vol.state, IndexState::Ready) {
            return Err("Volume not ready");
        }
        (vol.journal_id, vol.acl_epoch)
    };
    let restricted = walk_as(client, handle, drive, ROOT_FRN, &format!("{drive}:\\"));
    eprintln!(
        "[SCOPE] {drive}:\\ access scope built ms={}",
        started.elapsed().as_millis()
    );
    Ok(Entry {
        restricted: Arc::new(restricted),
        journal_id,
        acl_epoch,
        built_at: Instant::now(),
    })
}

/// The client's view of the whole volume, cached per logon session.
pub(crate) fn scope_for(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
) -> Result<ClientScope, &'static str> {
    if client.is_admin {
        return Ok(ClientScope::Full);
    }
    let (journal_id, acl_epoch) = {
        let vol = handle.read();
        (vol.journal_id, vol.acl_epoch)
    };
    let slot = slot_for((drive, client.logon_id, client.sandbox));
    // Concurrent requests of one session wait for a single build.
    let mut entry = slot.lock().unwrap_or_else(|poison| poison.into_inner());
    let fresh = entry.as_ref().is_some_and(|entry| {
        entry.journal_id == journal_id
            && entry.acl_epoch == acl_epoch
            && entry.built_at.elapsed() < SCOPE_TTL
    });
    if !fresh {
        *entry = Some(build(client, handle, drive)?);
    }
    Ok(ClientScope::Restricted(
        entry
            .as_ref()
            .map(|entry| entry.restricted.clone())
            .unwrap_or_default(),
    ))
}

/// The nearest of `frn` and its ancestors that is in `restricted`.
fn restricted_ancestor(vol: &VolumeIndex, frn: u64, restricted: &HashSet<u64>) -> Option<u64> {
    let mut current = frn;
    for _ in 0..MAX_ANCESTOR_DEPTH {
        if restricted.contains(&current) {
            return Some(current);
        }
        let parent = vol.records.get(&current)?.parent_ref;
        if parent == current || parent == 0 {
            return None;
        }
        current = parent;
    }
    None
}

/// Decide what the client may see of directory `frn` at `path`.
pub(crate) fn dir_access(
    client: &ClientToken,
    scope: &ClientScope,
    handle: &VolumeIndexHandle,
    frn: u64,
    path: &str,
) -> Result<DirAccess, &'static str> {
    let ClientScope::Restricted(restricted) = scope else {
        return Ok(DirAccess::Visible(None));
    };
    let ancestor = {
        let vol = handle.read();
        vol.records
            .get(&frn)
            .is_some()
            .then(|| restricted_ancestor(&vol, frn, restricted))
    };
    match ancestor {
        // Not indexed yet (just created): its ancestors are unknown, so ask
        // the file system directly.
        None => match client.run_as(|| can_list_live(path)) {
            Ok(true) => Ok(DirAccess::Visible(Some(restricted.clone()))),
            _ => Ok(DirAccess::Denied),
        },
        Some(None) => Ok(DirAccess::Visible(Some(restricted.clone()))),
        Some(Some(hidden)) if hidden == frn => Ok(DirAccess::Denied),
        // Reachable below a denied ancestor (traverse checking is bypassed by
        // default on Windows): scope this subtree on its own.
        Some(_) => {
            let drive = handle.read().drive_letter;
            let local = walk_as(client, handle, drive, frn, path);
            if local.contains(&frn) {
                Ok(DirAccess::Denied)
            } else {
                Ok(DirAccess::Visible(Some(Arc::new(local))))
            }
        }
    }
}
