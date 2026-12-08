//! What part of a volume a pipe client may see.
//!
//! The index is built as LocalSystem and covers everything. Responses that
//! expose names or sizes of a subtree (Disk Analysis, folder sizes) must only
//! reveal directories the *client* can list, like Explorer would. Elevated
//! administrators see everything: they could read the MFT directly.
//!
//! Access is decided once per NTFS security id with `AccessCheck`; only
//! directories without a readable id are opened as the client. A scope is
//! kept per logon session and updated from the directories created, moved
//! or re-secured since it was built.

mod build;
mod descriptors;
mod incremental;
mod prefetch;
mod security_ids;
mod token;
mod walk;
mod warm;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::file_index::{IndexState, VolumeIndex};
use crate::volume_indices::VolumeIndexHandle;

pub(crate) use descriptors::cached_read_access;
pub(crate) use prefetch::prefetch;
pub(crate) use security_ids::{
    fill_in_background as fill_security_ids_in_background, fill_pending as fill_security_ids,
    progress as security_id_progress,
};
pub(crate) use token::ClientToken;
pub(crate) use warm::preparing as scope_preparing;

const ROOT_FRN: u64 = 5;
/// Changes are applied as they are journaled; a periodic full rebuild only
/// guards against a change the journal did not report.
const SCOPE_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_CACHED_SCOPES: usize = 8;
const MAX_ANCESTOR_DEPTH: usize = 256;
/// How long a folder-size request waits for the client's scope while a build
/// or another request's update holds it.
const REQUEST_SCOPE_WAIT: Duration = Duration::from_millis(500);
/// Changed subtrees a folder-size request re-decides itself. More are left to
/// a background update.
const REQUEST_MAX_CHANGED_ROOTS: usize = 64;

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
    decisions: build::Decisions,
    journal_id: u64,
    volume_serial: u32,
    /// Change log of the index the scope was built on, and its sequence the
    /// scope is current at.
    log_id: u64,
    seq: u64,
    built_at: Instant,
}

/// The index state a scope is current at.
struct Stamp {
    journal_id: u64,
    volume_serial: u32,
    log_id: u64,
    seq: u64,
}

impl Stamp {
    fn of(handle: &VolumeIndexHandle) -> Self {
        let vol = handle.read();
        Self {
            journal_id: vol.journal_id,
            volume_serial: vol.volume_serial,
            log_id: vol.scope_log_id(),
            seq: vol.scope_seq(),
        }
    }
}

/// A timed lock: a folder-size request must not queue behind a build.
type Slot = Arc<parking_lot::Mutex<Option<Entry>>>;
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
                    .and_then(|entry| entry.as_ref().map(|entry| entry.built_at))
            })
            .map(|(key, _)| *key);
        if let Some(key) = stale {
            cache.remove(&key);
        }
    }
    cache.entry(key).or_default().clone()
}

/// Build the whole volume's scope. `decisions` from an earlier scope of the
/// same volume are reused.
fn build(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
    mut decisions: build::Decisions,
) -> Result<Entry, &'static str> {
    let started = Instant::now();
    let (journal_id, volume_serial, log_id, seq) = {
        let vol = handle.read();
        if !matches!(vol.state, IndexState::Ready) {
            return Err("Volume not ready");
        }
        (
            vol.journal_id,
            vol.volume_serial,
            vol.scope_log_id(),
            vol.scope_seq(),
        )
    };
    // Ids still missing are read first: each one left would be decided by
    // opening its directory as the client. Only full builds wait for this;
    // they never run for a folder-size request.
    fill_security_ids(drive, handle, None, true, || false);
    let root_path = format!("{drive}:\\");
    let restricted = build::walk_as(client, handle, drive, ROOT_FRN, &root_path, &mut decisions);
    eprintln!(
        "[SCOPE] {drive}:\\ access scope built ms={}",
        started.elapsed().as_millis()
    );
    Ok(Entry {
        restricted: Arc::new(restricted),
        decisions,
        journal_id,
        volume_serial,
        log_id,
        seq,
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
    let stamp = Stamp::of(handle);
    let slot = slot_for((drive, client.logon_id, client.sandbox));
    // Concurrent requests of one session wait for a single build.
    let mut entry = slot.lock();
    let current = entry.as_mut().is_some_and(|entry| {
        bring_up_to_date(
            client,
            handle,
            drive,
            entry,
            &stamp,
            incremental::MAX_CHANGED_ROOTS,
        )
    });
    if !current {
        // Answers per security id stay valid for the same volume.
        let decisions = entry
            .take()
            .filter(|entry| entry.volume_serial == stamp.volume_serial)
            .map(|entry| entry.decisions)
            .unwrap_or_default();
        *entry = Some(build(client, handle, drive, decisions)?);
    }
    Ok(ClientScope::Restricted(
        entry
            .as_ref()
            .map(|entry| entry.restricted.clone())
            .unwrap_or_default(),
    ))
}

/// Brings `entry` up to date with the index at `stamp` by re-deciding at most
/// `max_changed_roots` changed subtrees. `false` when it must be rebuilt.
fn bring_up_to_date(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
    entry: &mut Entry,
    stamp: &Stamp,
    max_changed_roots: usize,
) -> bool {
    entry.journal_id == stamp.journal_id
        && entry.volume_serial == stamp.volume_serial
        && entry.log_id == stamp.log_id
        && entry.built_at.elapsed() < SCOPE_TTL
        && (entry.seq == stamp.seq
            || incremental::update(client, handle, drive, entry, max_changed_roots))
}

/// The client's view of the volume for a folder-size request, which must not
/// wait for heavy work: it would hold one of the few connections the service
/// allows a client process and stall every other request of the app.
///
/// A scope that is current, or that a few changed subtrees bring up to date,
/// is used. One that needs a full build (first use, expiry, too many or
/// forgotten changes) is built in the background, and the request gets
/// `ACCESS_SCOPE_PREPARING` meanwhile. An outdated scope is never used.
pub(crate) fn scope_for_request(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
) -> Result<ClientScope, &'static str> {
    if client.is_admin {
        return Ok(ClientScope::Full);
    }
    let stamp = Stamp::of(handle);
    let key = (drive, client.logon_id, client.sandbox);
    let slot = slot_for(key);
    {
        // Held by a background build or another request's update.
        let Some(mut entry) = slot.try_lock_for(REQUEST_SCOPE_WAIT) else {
            return Err(mtt_search_protocol::ACCESS_SCOPE_PREPARING);
        };
        if let Some(entry) = entry.as_mut() {
            if bring_up_to_date(
                client,
                handle,
                drive,
                entry,
                &stamp,
                REQUEST_MAX_CHANGED_ROOTS,
            ) {
                return Ok(ClientScope::Restricted(entry.restricted.clone()));
            }
        }
    }
    warm::start(client, handle, key);
    Err(mtt_search_protocol::ACCESS_SCOPE_PREPARING)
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
        None => match client.run_as(|| build::can_list_live(path)) {
            Ok(true) => Ok(DirAccess::Visible(Some(restricted.clone()))),
            _ => Ok(DirAccess::Denied),
        },
        Some(None) => Ok(DirAccess::Visible(Some(restricted.clone()))),
        Some(Some(hidden)) if hidden == frn => Ok(DirAccess::Denied),
        // Reachable below a denied ancestor (traverse checking is bypassed by
        // default on Windows): scope this subtree on its own.
        Some(_) => {
            let drive = handle.read().drive_letter;
            let local = build::walk_as(
                client,
                handle,
                drive,
                frn,
                path,
                &mut build::Decisions::new(),
            );
            if local.contains(&frn) {
                Ok(DirAccess::Denied)
            } else {
                Ok(DirAccess::Visible(Some(Arc::new(local))))
            }
        }
    }
}
