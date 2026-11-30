//! Directory access decisions shared across one client's requests.
//!
//! Every page and count of a search asks whether the client can read the
//! same parent directories. Decisions are kept per logon session and sandbox
//! class (the identity `access_scope` also caches by) for a short time, and
//! are dropped as soon as the volume reports a directory ACL change.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;

use crate::access_scope::ClientToken;
use crate::volume_indices::VolumeIndexHandle;

const DECISION_TTL: Duration = Duration::from_secs(30);
const MAX_CLIENTS: usize = 8;
const MAX_DECISIONS_PER_CLIENT: usize = 65_536;
const EPOCH_READ_TIMEOUT: Duration = Duration::from_millis(50);

/// (logon session, sandbox class)
pub(super) type ClientKey = (u64, u8);

#[derive(Clone, Copy)]
struct Decision {
    allowed: bool,
    acl_epoch: u64,
    decided_at: Instant,
}

struct ClientDecisions {
    by_path: HashMap<String, Decision>,
    used_at: Instant,
}

fn shared() -> &'static Mutex<HashMap<ClientKey, ClientDecisions>> {
    static SHARED: OnceLock<Mutex<HashMap<ClientKey, ClientDecisions>>> = OnceLock::new();
    SHARED.get_or_init(Default::default)
}

fn lookup(client: ClientKey, dir: &str, acl_epoch: u64) -> Option<bool> {
    let mut shared = shared().lock().unwrap_or_else(|poison| poison.into_inner());
    let decisions = shared.get_mut(&client)?;
    decisions.used_at = Instant::now();
    let decision = decisions.by_path.get(dir)?;
    (decision.acl_epoch == acl_epoch && decision.decided_at.elapsed() < DECISION_TTL)
        .then_some(decision.allowed)
}

fn store(client: ClientKey, dir: &str, allowed: bool, acl_epoch: u64) {
    let mut shared = shared().lock().unwrap_or_else(|poison| poison.into_inner());
    if shared.len() >= MAX_CLIENTS && !shared.contains_key(&client) {
        let least_recent = shared
            .iter()
            .min_by_key(|(_, decisions)| decisions.used_at)
            .map(|(key, _)| *key);
        if let Some(key) = least_recent {
            shared.remove(&key);
        }
    }
    let now = Instant::now();
    let decisions = shared.entry(client).or_insert_with(|| ClientDecisions {
        by_path: HashMap::new(),
        used_at: now,
    });
    if decisions.by_path.len() >= MAX_DECISIONS_PER_CLIENT {
        decisions.by_path.clear();
    }
    decisions.used_at = now;
    decisions.by_path.insert(
        dir.to_owned(),
        Decision {
            allowed,
            acl_epoch,
            decided_at: now,
        },
    );
}

fn drive_of(path: &str) -> Option<char> {
    let mut chars = path.chars();
    let drive = chars.next()?;
    (chars.next() == Some(':')).then(|| drive.to_ascii_uppercase())
}

/// Directory access decisions for one request.
pub(super) struct DirAuthorizer {
    client: Option<ClientKey>,
    acl_epochs: HashMap<char, u64>,
    local: HashMap<String, bool>,
}

impl DirAuthorizer {
    pub(super) fn new(client: Option<ClientKey>, acl_epochs: HashMap<char, u64>) -> Self {
        Self {
            client,
            acl_epochs,
            local: HashMap::with_capacity(64),
        }
    }

    /// Must run before the request impersonates the client: reading the
    /// client identity impersonates and reverts on its own.
    pub(super) fn for_pipe(pipe: HANDLE, handles: &[VolumeIndexHandle]) -> Self {
        let client = ClientToken::from_pipe(pipe)
            .map(|token| (token.logon_id, token.sandbox))
            .ok();
        let acl_epochs = handles
            .iter()
            .filter_map(|handle| {
                let index = handle.try_read_for(EPOCH_READ_TIMEOUT)?;
                Some((index.drive_letter.to_ascii_uppercase(), index.acl_epoch))
            })
            .collect();
        Self::new(client, acl_epochs)
    }

    /// Whether the client may read `dir`. `check` runs (as the client) only
    /// when no fresh decision is known.
    pub(super) fn is_allowed(&mut self, dir: &str, check: impl FnOnce(&str) -> bool) -> bool {
        if let Some(&allowed) = self.local.get(dir) {
            return allowed;
        }
        let shared_key = self
            .client
            .zip(drive_of(dir).and_then(|drive| self.acl_epochs.get(&drive).copied()));
        let allowed = match shared_key.and_then(|(client, epoch)| lookup(client, dir, epoch)) {
            Some(allowed) => allowed,
            None => {
                let allowed = check(dir);
                if let Some((client, epoch)) = shared_key {
                    store(client, dir, allowed, epoch);
                }
                allowed
            }
        };
        self.local.insert(dir.to_owned(), allowed);
        allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authorizer(client: ClientKey, epoch: u64) -> DirAuthorizer {
        DirAuthorizer::new(Some(client), HashMap::from([('C', epoch)]))
    }

    #[test]
    fn a_decision_is_reused_by_the_next_request_of_the_same_client() {
        let client = (0xA11CE, 0);
        assert!(authorizer(client, 1).is_allowed(r"C:\Data", |_| true));
        assert!(authorizer(client, 1).is_allowed(r"C:\Data", |_| panic!("decision is cached")));
    }

    #[test]
    fn an_acl_change_or_another_client_checks_again() {
        let client = (0xB0B, 0);
        assert!(!authorizer(client, 1).is_allowed(r"C:\Data", |_| false));

        assert!(authorizer(client, 2).is_allowed(r"C:\Data", |_| true));
        assert!(authorizer((0xB0B, 1), 2).is_allowed(r"C:\Data", |_| true));
    }

    #[test]
    fn without_a_client_identity_decisions_stay_in_the_request() {
        let mut first = DirAuthorizer::new(None, HashMap::from([('C', 1)]));
        assert!(first.is_allowed(r"C:\Data", |_| true));
        assert!(first.is_allowed(r"C:\Data", |_| panic!("request-local decision")));

        let mut checks = 0;
        DirAuthorizer::new(None, HashMap::from([('C', 1)])).is_allowed(r"C:\Data", |_| {
            checks += 1;
            true
        });
        assert_eq!(checks, 1);
    }
}
