//! Builds a client's scope in the background: ahead of its first folder-size
//! request, so the app can report the wait instead of showing empty sizes,
//! and whenever a folder-size request finds it needs a full build.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use super::{slot_for, ClientToken, SlotKey};
use crate::file_index::IndexState;
use crate::volume_indices::VolumeIndexHandle;

fn warming() -> &'static Mutex<HashSet<SlotKey>> {
    static WARMING: OnceLock<Mutex<HashSet<SlotKey>>> = OnceLock::new();
    WARMING.get_or_init(Default::default)
}

/// Whether the client's scope of this volume is still being prepared. Starts
/// building it in the background the first time it is asked for. Elevated
/// clients and volumes whose sizes the index does not serve never wait.
pub(crate) fn preparing(client: &ClientToken, handle: &VolumeIndexHandle) -> bool {
    let drive = {
        let vol = handle.read();
        if client.is_admin || vol.journal_id == 0 || !matches!(vol.state, IndexState::Ready) {
            return false;
        }
        vol.drive_letter
    };
    let key = (drive, client.logon_id, client.sandbox);
    if warming()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .contains(&key)
    {
        return true;
    }
    // Any entry, even an expired one, means this session already waited once.
    if slot_for(key)
        .try_lock()
        .is_some_and(|entry| entry.is_some())
    {
        return false;
    }
    start(client, handle, key)
}

/// Builds or updates the scope of `key` on a background thread, unless one
/// already is. Returns whether a build is running.
pub(super) fn start(client: &ClientToken, handle: &VolumeIndexHandle, key: SlotKey) -> bool {
    if !warming()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(key)
    {
        return true;
    }
    let client = client.clone();
    let handle = handle.clone();
    let drive = key.0;
    let spawned = std::thread::Builder::new()
        .name("scope-warm".into())
        .spawn(move || {
            if let Err(error) = super::scope_for(&client, &handle, drive) {
                eprintln!("[SCOPE] {drive}:\\ warm-up skipped: {error}");
            }
            warming()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&key);
        });
    if spawned.is_err() {
        warming()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&key);
        return false;
    }
    true
}
