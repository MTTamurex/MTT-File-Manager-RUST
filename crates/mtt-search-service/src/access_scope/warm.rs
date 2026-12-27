//! Build the client's scope before its first folder-size request and renew it
//! during status checks while the previous scope is still usable.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use super::{
    cache::status_slot, incremental::needs_catch_up, ClientToken, Entry, RestrictedDirs, Slot,
    SlotKey, Stamp,
};
use crate::file_index::{IndexState, VolumeIndex};
use crate::volume_indices::VolumeIndexHandle;

// The UI checks every 30 seconds, or the idle worker every minute. Leave at
// least another 30 seconds for the walk after the next scheduled check.
const RENEW_BEFORE: Duration = Duration::from_secs(90);
const JOURNAL_RETRY_DELAY: Duration = Duration::from_millis(250);

pub(super) enum Task {
    Prepare,
    Renew,
}

fn warming() -> &'static Mutex<HashSet<SlotKey>> {
    static WARMING: OnceLock<Mutex<HashSet<SlotKey>>> = OnceLock::new();
    WARMING.get_or_init(Default::default)
}

// A failed spawn or an unwinding worker must also allow a later attempt.
struct WarmGuard(SlotKey);

impl Drop for WarmGuard {
    fn drop(&mut self) {
        warming()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&self.0);
    }
}

// A journal batch can start after GetStatus replies or during the walk.
// Give its writer one chance to finish before abandoning the background work.
fn worker_stamp(handle: &VolumeIndexHandle, wait: impl FnOnce(Duration)) -> Option<Stamp> {
    let mut vol = handle.read();
    if matches!(vol.state, IndexState::Ready) && vol.journal_refresh_in_progress {
        drop(vol);
        wait(JOURNAL_RETRY_DELAY);
        vol = handle.read();
    }
    (matches!(vol.state, IndexState::Ready) && !vol.journal_refresh_in_progress)
        .then(|| Stamp::of(&vol))
}

/// Report a wait only when the client needs a scope before it can read sizes.
/// A proactive renewal is silent and does not change the old scope's deadline.
pub(crate) fn preparing(client: &ClientToken, handle: &VolumeIndexHandle) -> bool {
    let vol = handle.read();
    if client.key.is_admin || vol.journal_id == 0 || !matches!(vol.state, IndexState::Ready) {
        return false;
    }
    let key = SlotKey::new(client, vol.drive_letter, vol.scope_log_id());
    let Some(slot) = status_slot(key) else {
        return false;
    };
    // Never wait for the slot with the volume locked: builders need write access.
    let Some(cached) = slot.try_lock() else {
        return true;
    };
    let entry = cached
        .as_ref()
        .filter(|entry| entry.stamp.volume.matches(&vol));
    let remaining = entry.map_or(Duration::ZERO, |entry| entry.remaining());
    let backlog = entry.is_some_and(|entry| needs_catch_up(&vol, entry));
    if remaining > RENEW_BEFORE && !backlog {
        return false;
    }
    // A partial journal cannot serve sizes. Report pending work so a status
    // retry can start it once the journal reaches its tail.
    if vol.journal_refresh_in_progress {
        return true;
    }
    let task = if !remaining.is_zero() && remaining <= RENEW_BEFORE {
        Task::Renew
    } else {
        Task::Prepare
    };
    drop(cached);
    drop(vol);
    let running = start(client, handle, key, slot, task);
    running && (remaining.is_zero() || backlog)
}

/// Build beside the current scope. Folder requests can still validate and
/// update it normally, including refusing it once its ten minutes are up.
fn renew(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    slot: Slot,
    stamp: Stamp,
) -> Result<(), &'static str> {
    let (previous, decisions) = {
        let cached = slot.lock();
        let Some(entry) = cached.as_ref() else {
            return Ok(());
        };
        if entry.stamp.volume != stamp.volume || entry.remaining() > RENEW_BEFORE {
            return Ok(());
        }
        (entry.restricted.clone(), entry.decisions.clone())
    };
    let drive = stamp.volume.drive;
    let mut fresh = super::build(client, handle, stamp, decisions)?;
    // A busy volume can change during the walk. Catch up outside the slot.
    let Some(latest) = worker_stamp(handle, std::thread::sleep) else {
        return Ok(());
    };
    if !super::bring_up_to_date(
        client,
        handle,
        drive,
        &mut fresh,
        &latest,
        super::incremental::BACKGROUND_LIMIT,
    ) {
        return Ok(());
    }
    // Keep both guards through the replacement.
    publish(&mut slot.lock(), &handle.read(), &previous, fresh);
    Ok(())
}

fn publish(cached: &mut Option<Entry>, vol: &VolumeIndex, previous: &RestrictedDirs, fresh: Entry) {
    if !matches!(vol.state, IndexState::Ready)
        || vol.journal_refresh_in_progress
        || !fresh.stamp.matches(vol)
        || fresh.remaining().is_zero()
    {
        return;
    }
    // A concurrent request may have applied a change or retried a live check.
    // Preserve its newer decisions even if the journal sequence did not move.
    if cached
        .as_ref()
        .is_some_and(|entry| entry.restricted.same_snapshot(previous))
    {
        *cached = Some(fresh);
    }
}

/// Builds or updates the scope of `key` on a background thread, unless one
/// already is. Returns whether a build is running.
pub(super) fn start(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    key: SlotKey,
    slot: Slot,
    task: Task,
) -> bool {
    if !warming()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(key)
    {
        return true;
    }
    let guard = WarmGuard(key);
    let client = client.clone();
    let handle = handle.clone();
    let drive = key.drive;
    std::thread::Builder::new()
        .name("scope-warm".into())
        .spawn(move || {
            let _guard = guard;
            let _operation = crate::memory_trim::begin_trim_exclusion();
            // The journal may have advanced or the drive may have been
            // remounted while this worker was waiting to run.
            let Some(stamp) = worker_stamp(&handle, std::thread::sleep) else {
                return;
            };
            if stamp.volume.generation != key.log_id || stamp.volume.drive != drive {
                return;
            }
            let result = match task {
                Task::Renew => renew(&client, &handle, slot, stamp),
                Task::Prepare => super::scope_in_slot(&client, &handle, &slot, stamp).map(drop),
            };
            if let Err(error) = result {
                eprintln!("[SCOPE] {drive}:\\ warm-up skipped: {error}");
            }
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::super::{incremental::REQUEST_MAX_DIRS, ROOT_FRN};
    use super::*;
    use std::time::Instant;

    #[test]
    fn journal_starting_after_status_is_rechecked_without_holding_the_index() {
        let mut vol = VolumeIndex::empty('C');
        vol.state = IndexState::Ready;
        let before = vol.scope_seq();
        vol.journal_refresh_in_progress = true;
        let handle = crate::volume_indices::handle_from(vol);
        let current = worker_stamp(&handle, |delay| {
            assert_eq!(delay, JOURNAL_RETRY_DELAY);
            let mut vol = handle.try_write().expect("journal writer was blocked");
            vol.note_scope_change(10);
            vol.journal_refresh_in_progress = false;
        })
        .expect("the worker abandoned a completed journal");
        assert_ne!(current.seq, before);
        assert!(current.matches(&handle.read()));

        handle.write().journal_refresh_in_progress = true;
        let mut waits = 0;
        assert!(worker_stamp(&handle, |_| waits += 1).is_none());
        assert_eq!(waits, 1);
    }

    #[test]
    fn a_small_change_can_wait_for_the_request_but_a_root_edit_cannot() {
        let mut vol = VolumeIndex::empty('C');
        let cached = Entry::for_test(&vol);
        vol.note_scope_change(10);
        assert!(!needs_catch_up(&vol, &cached));
        vol.note_scope_change(ROOT_FRN);
        assert!(needs_catch_up(&vol, &cached));
        assert!(!needs_catch_up(&vol, &Entry::for_test(&vol)));
    }

    #[test]
    fn due_live_checks_share_the_request_limit_with_journal_changes() {
        let mut vol = VolumeIndex::empty('C');
        let mut cached = Entry::for_test(&vol);
        cached.retry = (10..).take(REQUEST_MAX_DIRS).collect();
        assert!(!needs_catch_up(&vol, &cached));
        vol.note_scope_change(6);
        assert!(needs_catch_up(&vol, &cached));
        cached.retry_at = Instant::now() + super::super::LIVE_RETRY_DELAY;
        assert!(!needs_catch_up(&vol, &cached));
        cached.stamp = Stamp::of(&vol);
        cached.retry_at = Instant::now();
        cached.retry.insert(6);
        assert!(needs_catch_up(&vol, &cached));
    }

    #[test]
    fn a_live_retry_counts_its_descendants_against_the_same_budget() {
        let mut vol = VolumeIndex::empty('C');
        assert!(vol.insert_record(10, "parent", ROOT_FRN, true, false));
        vol.warm_totals();
        let mut cached = Entry::for_test(&vol);
        cached.retry.insert(10);
        for frn in 11..74 {
            assert!(vol.insert_record(frn, &format!("child{frn}"), 10, true, false));
        }
        assert!(!needs_catch_up(&vol, &cached));
        assert!(vol.insert_record(74, "deep", 73, true, false));
        assert!(needs_catch_up(&vol, &cached));
        cached.retry_at = Instant::now() + super::super::LIVE_RETRY_DELAY;
        assert!(!needs_catch_up(&vol, &cached));
    }

    #[test]
    fn renewal_does_not_overwrite_a_live_retry_or_a_journal_change() {
        let mut vol = VolumeIndex::empty('C');
        vol.state = IndexState::Ready;
        let original = Entry::for_test(&vol);
        let previous = original.restricted.clone();
        let mut cached = Some(original);
        let unchanged = |cached: &Option<Entry>| {
            assert!(cached.as_ref().unwrap().restricted.same_snapshot(&previous));
        };
        // Same sequence, different permission decisions.
        publish(
            &mut cached,
            &vol,
            &RestrictedDirs::default(),
            Entry::for_test(&vol),
        );
        unchanged(&cached);
        let fresh = Entry::for_test(&vol);
        vol.note_scope_change(10);
        publish(&mut cached, &vol, &previous, fresh);
        unchanged(&cached);
        // An unfinished journal batch may not have advanced the sequence yet.
        vol.journal_refresh_in_progress = true;
        publish(&mut cached, &vol, &previous, Entry::for_test(&vol));
        unchanged(&cached);
    }
}
