//! What part of a volume a pipe client may see.
//!
//! The index is built as LocalSystem and covers everything. Responses that
//! expose names or sizes of a subtree (Disk Analysis, folder sizes) must only
//! reveal directories the *client* can list, like Explorer would. Elevated
//! administrators see everything: they could read the MFT directly.
//!
//! Access is decided once per NTFS security id with `AccessCheck`; only
//! directories without a readable id are opened as the client. A scope is
//! kept per client security context and updated from the directories created, moved
//! or re-secured since it was built.

mod build;
mod cache;
mod descriptors;
mod device;
mod directory;
mod incremental;
mod live;
mod native_open;
mod prefetch;
mod restrictions;
mod security_ids;
mod snapshot;
mod token;
mod walk;
mod warm;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::file_index::{directory_chain, IndexState, VolumeIndex};
use crate::volume_indices::VolumeIndexHandle;

use cache::slot_for;
pub(crate) use descriptors::DescriptorCache;
pub(crate) use device::Device;
pub(crate) use directory::{dir_access, DirAccess, DirectoryUse};
pub(crate) use live::{DirectoryIdentity, IndexedVolume};
pub(crate) use native_open::open_child;
pub(crate) use prefetch::prefetch;
pub(crate) use restrictions::RestrictedDirs;
pub(crate) use security_ids::{
    fill_in_background as fill_security_ids_in_background, fill_pending as fill_security_ids,
    progress as security_id_progress,
};
pub(crate) use snapshot::AccessSnapshot;
pub(crate) use token::{ClientKey, ClientToken};
pub(crate) use warm::preparing as scope_preparing;

const ROOT_FRN: u64 = 5;
/// Changes are applied as they are journaled; a periodic full rebuild only
/// guards against a change the journal did not report.
const SCOPE_TTL: Duration = Duration::from_secs(10 * 60);
const LIVE_RETRY_DELAY: Duration = Duration::from_secs(5);
/// How long a folder-size request waits for the client's scope while a build
/// or another request's update holds it.
const REQUEST_SCOPE_WAIT: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub(crate) enum ClientScope {
    Full,
    Restricted(RestrictedDirs, Stamp),
}

struct Entry {
    restricted: RestrictedDirs,
    retry: HashSet<u64>,
    retry_at: Instant,
    decisions: build::Decisions,
    stamp: Stamp,
    /// Only a successful full build sets a new deadline.
    expires_at: Instant,
}

impl Entry {
    fn remaining(&self) -> Duration {
        self.expires_at.saturating_duration_since(Instant::now())
    }

    fn retry_due(&self) -> bool {
        !self.retry.is_empty() && Instant::now() >= self.retry_at
    }

    #[cfg(test)]
    fn for_test(vol: &VolumeIndex) -> Self {
        Self {
            restricted: RestrictedDirs::default(),
            retry: HashSet::new(),
            retry_at: Instant::now(),
            decisions: Default::default(),
            stamp: Stamp::of(vol),
            expires_at: Instant::now() + SCOPE_TTL,
        }
    }
}

/// The index state a scope is current at.
#[derive(Clone)]
pub(crate) struct Stamp {
    volume: IndexedVolume,
    seq: u64,
}

impl Stamp {
    pub(crate) fn of(vol: &VolumeIndex) -> Self {
        Self {
            volume: IndexedVolume::of(vol),
            seq: vol.scope_seq(),
        }
    }

    pub(crate) fn matches(&self, vol: &VolumeIndex) -> bool {
        self.volume.matches(vol) && self.seq == vol.scope_seq()
    }
}

/// A timed lock: a folder-size request must not queue behind a build.
type Slot = Arc<parking_lot::Mutex<Option<Entry>>>;
/// An old index can still be warming when its drive letter is reused.
/// Separate the builds by index identity, not by the changing USN sequence.
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct SlotKey {
    drive: char,
    client: ClientKey,
    log_id: u64,
}

impl SlotKey {
    fn new(client: &ClientToken, drive: char, log_id: u64) -> Self {
        Self {
            drive,
            client: client.key,
            log_id,
        }
    }
}

#[cfg(test)]
fn fixture_slot(client: &ClientToken, handle: &VolumeIndexHandle) -> Slot {
    let vol = handle.read();
    slot_for(SlotKey::new(client, vol.drive_letter, vol.scope_log_id()))
}

#[cfg(test)]
pub(crate) fn advance_scope_age(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    elapsed: Duration,
) -> Duration {
    let slot = fixture_slot(client, handle);
    let mut guard = slot.lock();
    let entry = guard.as_mut().expect("the fixture scope must be warm");
    entry.expires_at -= elapsed;
    SCOPE_TTL.saturating_sub(entry.remaining())
}

#[cfg(test)]
pub(crate) fn expire_live_retry(client: &ClientToken, handle: &VolumeIndexHandle) -> HashSet<u64> {
    let slot = fixture_slot(client, handle);
    let mut guard = slot.lock();
    let entry = guard.as_mut().expect("the fixture scope must be warm");
    entry.retry_at = Instant::now();
    entry.retry.clone()
}

/// Build the whole volume's scope. `decisions` from an earlier scope of the
/// same volume are reused.
fn build(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    stamp: Stamp,
    mut decisions: build::Decisions,
) -> Result<Entry, &'static str> {
    let started = Instant::now();
    let drive = stamp.volume.drive;
    {
        let vol = handle.read();
        if !matches!(vol.state, IndexState::Ready) || !stamp.volume.matches(&vol) {
            return Err("Volume not ready");
        }
    }
    // Ids still missing are read first: each one left would be decided by
    // opening its directory as the client. Only full builds wait for this;
    // they never run for a folder-size request.
    if stamp.volume.journal_id != 0 {
        fill_security_ids(drive, handle, None, true, || false);
    }
    let root_path = format!("{drive}:\\");
    let result = build::walk_as(
        client,
        handle,
        &stamp.volume,
        ROOT_FRN,
        &root_path,
        &mut decisions,
    )?;
    eprintln!(
        "[SCOPE] {drive}:\\ access scope built ms={}",
        started.elapsed().as_millis()
    );
    Ok(Entry {
        restricted: RestrictedDirs::new(result.restricted),
        retry: result.retry,
        retry_at: Instant::now() + LIVE_RETRY_DELAY,
        decisions,
        stamp,
        expires_at: Instant::now() + SCOPE_TTL,
    })
}

/// The client's view of the whole volume, cached per security context.
pub(crate) fn scope_for(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
) -> Result<ClientScope, &'static str> {
    if client.key.is_admin {
        return Ok(ClientScope::Full);
    }
    let stamp = Stamp::of(&handle.read());
    let slot = slot_for(SlotKey::new(client, drive, stamp.volume.generation));
    scope_in_slot(client, handle, &slot, stamp)
}

fn scope_in_slot(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    slot: &Slot,
    stamp: Stamp,
) -> Result<ClientScope, &'static str> {
    let drive = stamp.volume.drive;
    // Concurrent requests of one session wait for a single build.
    let mut entry = slot.lock();
    let current = entry.as_mut().is_some_and(|entry| {
        bring_up_to_date(
            client,
            handle,
            drive,
            entry,
            &stamp,
            incremental::BACKGROUND_LIMIT,
        )
    });
    if !current {
        // Answers per security id stay valid for the same volume.
        let decisions = entry
            .take()
            .filter(|entry| entry.stamp.volume == stamp.volume)
            .map(|entry| entry.decisions)
            .unwrap_or_default();
        *entry = Some(build(client, handle, stamp, decisions)?);
    }
    let entry = entry.as_ref().ok_or("Authorization failed")?;
    Ok(ClientScope::Restricted(
        entry.restricted.clone(),
        entry.stamp.clone(),
    ))
}

/// Brings `entry` up to date within the caller's work limit. `false` when
/// the update needs a worker or a full rebuild.
fn bring_up_to_date(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
    entry: &mut Entry,
    stamp: &Stamp,
    limit: incremental::Limit,
) -> bool {
    if entry.stamp.volume != stamp.volume || entry.remaining().is_zero() {
        return false;
    }
    if entry.stamp.seq == stamp.seq && !entry.retry_due() {
        return true;
    }
    // Checking a changed subtree can take the rest of the scope's lifetime.
    incremental::update(client, handle, drive, entry, limit) && !entry.remaining().is_zero()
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
    if client.key.is_admin {
        return Ok(ClientScope::Full);
    }
    let stamp = Stamp::of(&handle.read());
    let key = SlotKey::new(client, drive, stamp.volume.generation);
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
                incremental::Limit::Request,
            ) {
                return Ok(ClientScope::Restricted(
                    entry.restricted.clone(),
                    entry.stamp.clone(),
                ));
            }
        }
    }
    warm::start(client, handle, key, slot, warm::Task::Prepare);
    Err(mtt_search_protocol::ACCESS_SCOPE_PREPARING)
}

/// The volume walk stops at denials and never visits orphaned subtrees.
/// Only reuse its decisions if we can trace the path back to the root.
fn covered_by_scope(vol: &VolumeIndex, frn: u64, restricted: &HashSet<u64>) -> bool {
    for current in directory_chain(&vol.records, frn) {
        if restricted.contains(&current) {
            return false;
        }
        if current == ROOT_FRN {
            return true;
        }
    }
    false
}
