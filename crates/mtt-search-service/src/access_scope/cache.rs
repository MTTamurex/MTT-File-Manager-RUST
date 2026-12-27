//! Cache admission for client requests and speculative status checks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use super::{Slot, SlotKey};

const MAX_CACHED_SCOPES: usize = 8;
type Slots = HashMap<SlotKey, Slot>;

enum SlotUse {
    Request,
    Status,
}

fn reserve(cache: &mut Slots, key: SlotKey, usage: SlotUse) -> Option<Slot> {
    let status = matches!(usage, SlotUse::Status);
    let needed = cache.len() + usize::from(!cache.contains_key(&key));
    if needed > MAX_CACHED_SCOPES {
        // A foreground burst can exceed the limit when every slot is in use.
        // Always protect the entry requested by an explicit query.
        let mut idle: Vec<_> = cache
            .iter()
            .filter(|(candidate, _)| status || **candidate != key)
            .filter(|(_, slot)| Arc::strong_count(slot) == 1)
            .filter_map(|(key, slot)| {
                let entry = slot.try_lock()?;
                Some((*key, entry.as_ref().map(|entry| entry.expires_at)))
            })
            .collect();
        idle.sort_unstable_by_key(|(_, deadline)| *deadline);
        let now = Instant::now();
        for (victim, deadline) in idle.into_iter().take(needed - MAX_CACHED_SCOPES) {
            // GetStatus visits every drive. Let surplus entries expire without
            // renewing them indefinitely or displacing a usable scope.
            if status && deadline.is_some_and(|end| end > now) {
                if victim == key {
                    return None;
                }
                continue;
            }
            cache.remove(&victim);
        }
        if status && cache.len() >= MAX_CACHED_SCOPES {
            return cache.get(&key).cloned();
        }
    }
    Some(cache.entry(key).or_default().clone())
}

fn reserve_slot(key: SlotKey, usage: SlotUse) -> Option<Slot> {
    static CACHE: OnceLock<Mutex<Slots>> = OnceLock::new();
    let mut slots = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    reserve(&mut slots, key, usage)
}

pub(super) fn slot_for(key: SlotKey) -> Slot {
    reserve_slot(key, SlotUse::Request).expect("only speculative status checks can be skipped")
}

pub(super) fn status_slot(key: SlotKey) -> Option<Slot> {
    reserve_slot(key, SlotUse::Status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access_scope::{ClientKey, Entry};
    use crate::file_index::VolumeIndex;
    use std::time::Duration;

    fn key(log_id: usize) -> SlotKey {
        SlotKey {
            drive: 'C',
            client: ClientKey {
                logon_id: 1,
                modified_id: 1,
                sandbox: 0,
                is_admin: false,
            },
            log_id: log_id as u64,
        }
    }

    #[test]
    fn an_explicit_request_reclaims_temporary_overflow_after_a_burst() {
        let mut slots = Slots::new();
        let held: Vec<_> = (0..MAX_CACHED_SCOPES)
            .map(|i| reserve(&mut slots, key(i), SlotUse::Status).unwrap())
            .collect();
        let requested = key(MAX_CACHED_SCOPES);
        assert!(reserve(&mut slots, requested, SlotUse::Status).is_none());
        let first = reserve(&mut slots, requested, SlotUse::Request).unwrap();
        let other = key(MAX_CACHED_SCOPES + 1);
        let second = reserve(&mut slots, other, SlotUse::Request).unwrap();
        assert_eq!(slots.len(), MAX_CACHED_SCOPES + 2);
        drop(held);

        let same = reserve(&mut slots, requested, SlotUse::Request).unwrap();
        assert!(Arc::ptr_eq(&first, &same));
        assert!(Arc::ptr_eq(&second, &slots[&other]));
        assert_eq!(slots.len(), MAX_CACHED_SCOPES);
    }

    #[test]
    fn idle_checks_let_the_surplus_expire_without_evicting_valid_permissions() {
        let mut slots = Slots::new();
        let vol = VolumeIndex::empty('C');
        let now = Instant::now();
        for i in 0..=MAX_CACHED_SCOPES {
            let mut entry = Entry::for_test(&vol);
            entry.expires_at = now + Duration::from_secs(30 + i as u64);
            *slots.entry(key(i)).or_default().lock() = Some(entry);
        }
        let oldest = key(0);
        assert!(reserve(&mut slots, oldest, SlotUse::Status).is_none());
        assert!(reserve(&mut slots, key(1), SlotUse::Status).is_some());
        assert_eq!(slots.len(), MAX_CACHED_SCOPES + 1);

        slots[&oldest].lock().as_mut().unwrap().expires_at = now;
        assert!(reserve(&mut slots, oldest, SlotUse::Status).is_none());
        assert!(!slots.contains_key(&oldest));
        assert_eq!(slots.len(), MAX_CACHED_SCOPES);
    }
}
