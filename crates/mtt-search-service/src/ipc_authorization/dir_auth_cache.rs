//! Directory access decisions shared across one client's requests.
//!
//! Every page and count of a search asks whether the client can read the
//! same parent directories. Decisions are kept per client security context
//! (the same key as `access_scope`) for a short time. A directory creation,
//! move or ACL change invalidates the previous decisions on the volume.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;

use crate::access_scope::{AccessSnapshot, ClientKey, ClientToken, DescriptorCache};
use crate::file_index::DirSecurity;
use crate::volume_indices::VolumeIndexHandle;

const DECISION_TTL: Duration = Duration::from_secs(30);
const MAX_CLIENTS: usize = 8;
const MAX_DECISIONS_PER_CLIENT: usize = 65_536;
const EPOCH_READ_TIMEOUT: Duration = Duration::from_millis(50);

#[derive(Clone, Copy)]
struct Decision {
    allowed: bool,
    security: DirSecurity,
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

fn lookup(client: ClientKey, dir: &str, security: DirSecurity) -> Option<bool> {
    let mut shared = shared().lock().unwrap_or_else(|poison| poison.into_inner());
    let decisions = shared.get_mut(&client)?;
    decisions.used_at = Instant::now();
    let decision = decisions.by_path.get(dir)?;
    (decision.security == security && decision.decided_at.elapsed() < DECISION_TTL)
        .then_some(decision.allowed)
}

fn store(client: ClientKey, dir: &str, allowed: bool, security: DirSecurity) {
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
            security,
            decided_at: now,
        },
    );
}

/// The index lock is released before authorizing each batch. A volume handle
/// may even be repopulated with a replacement index while these checks run.
struct RequestVolume {
    handle: VolumeIndexHandle,
    snapshot: AccessSnapshot,
    cache: DescriptorCache,
    used: bool,
}

impl RequestVolume {
    fn capture(handle: &VolumeIndexHandle) -> Option<(u64, Self)> {
        let index = handle.try_read_for(EPOCH_READ_TIMEOUT)?;
        Some((
            index.scope_log_id(),
            Self {
                handle: handle.clone(),
                snapshot: AccessSnapshot::capture(&index),
                cache: index.descriptors().clone(),
                used: false,
            },
        ))
    }

    fn current(&self) -> bool {
        !self.used
            || self
                .handle
                .try_read_for(EPOCH_READ_TIMEOUT)
                .is_some_and(|index| self.snapshot.current(&index))
    }
}

/// Directory access decisions for one request.
pub(super) struct DirAuthorizer {
    client: Option<ClientKey>,
    volumes: HashMap<u64, RequestVolume>,
    stale: bool,
    local: HashMap<String, (DirSecurity, bool)>,
    /// Decides from cached security descriptors, without opening directories.
    token: Option<ClientToken>,
}

impl DirAuthorizer {
    /// Must run before the request impersonates the client: reading the
    /// client identity impersonates and reverts on its own.
    pub(super) fn for_pipe(pipe: HANDLE, handles: &[VolumeIndexHandle]) -> Self {
        let token = ClientToken::from_pipe(pipe).ok();
        let client = token.as_ref().map(|token| token.key);
        let volumes = handles.iter().filter_map(RequestVolume::capture).collect();
        Self {
            token,
            client,
            volumes,
            stale: false,
            local: HashMap::with_capacity(64),
        }
    }

    /// Check once per used volume before releasing a result or a count.
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.stale || !self.volumes.values().all(RequestVolume::current) {
            return Err(mtt_search_protocol::SEARCH_INDEX_BUSY.to_owned());
        }
        Ok(())
    }

    /// Whether the client may read `dir`. Without a fresh decision, the
    /// cached descriptor decides. A miss requires a live, matching directory.
    pub(super) fn is_allowed(&mut self, dir: &str, security: DirSecurity) -> bool {
        let Some(snapshot) = self.volumes.get_mut(&security.generation) else {
            self.stale = true;
            return false;
        };
        snapshot.used = true;
        self.decide(dir, security, |request| {
            let volume = request.volumes.get(&security.generation)?;
            request
                .token
                .as_ref()
                .zip(security.id)
                .and_then(|(token, id)| volume.cache.cached_read_access(token.handle(), id))
                .or_else(|| volume.snapshot.volume.can_read(dir, security.frn))
        })
    }

    fn decide(
        &mut self,
        dir: &str,
        security: DirSecurity,
        check: impl FnOnce(&Self) -> Option<bool>,
    ) -> bool {
        if let Some(&(previous, allowed)) = self.local.get(dir) {
            if previous == security {
                return allowed;
            }
        }
        let allowed = match self.client.and_then(|client| lookup(client, dir, security)) {
            Some(allowed) => allowed,
            None => {
                let Some(allowed) = check(self) else {
                    // Avoid another open for every file in this directory, but
                    // give the next request a chance to retry transient errors.
                    self.local.insert(dir.to_owned(), (security, false));
                    return false;
                };
                if let Some(client) = self.client {
                    store(client, dir, allowed, security);
                }
                allowed
            }
        };
        self.local.insert(dir.to_owned(), (security, allowed));
        allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(logon_id: u64) -> ClientKey {
        ClientKey {
            logon_id,
            modified_id: 1,
            sandbox: 0,
            is_admin: false,
        }
    }

    fn authorizer(client: Option<ClientKey>) -> DirAuthorizer {
        DirAuthorizer {
            client,
            volumes: HashMap::new(),
            stale: false,
            local: HashMap::new(),
            token: None,
        }
    }

    fn security(access_epoch: u64) -> DirSecurity {
        DirSecurity {
            generation: 1,
            access_epoch,
            frn: 20,
            id: Some(7),
        }
    }

    #[test]
    fn a_decision_is_reused_by_the_next_request_of_the_same_client() {
        let client = Some(key(0xA11CE));
        assert!(authorizer(client).decide(r"C:\Data", security(1), |_| Some(true)));
        assert!(
            authorizer(client).decide(r"C:\Data", security(1), |_| panic!("decision is cached"))
        );
    }

    #[test]
    fn an_acl_change_or_another_client_checks_again() {
        let original = key(0xB0B);
        let client = Some(original);
        assert!(!authorizer(client).decide(r"C:\Data", security(1), |_| Some(false)));
        for other in [
            ClientKey {
                sandbox: 1,
                ..original
            },
            ClientKey {
                modified_id: 2,
                ..original
            },
            ClientKey {
                is_admin: true,
                ..original
            },
        ] {
            assert!(authorizer(Some(other)).decide(r"C:\Data", security(1), |_| Some(true)));
        }
        let mut next = authorizer(client);
        assert!(next.decide(r"C:\Data", security(2), |_| Some(true)));
        assert!(!next.decide(r"C:\Data", security(3), |_| Some(false)));
    }

    #[test]
    fn remount_and_transient_errors_require_fresh_checks() {
        let client = Some(key(0xCAB));
        let dir = r"C:\Data";
        let remounted = DirSecurity {
            generation: 2,
            ..security(1)
        };
        let mut request = authorizer(client);
        assert!(request.decide(dir, security(1), |_| Some(true)));
        assert!(!request.decide(dir, remounted, |_| None));
        assert!(!request.decide(dir, remounted, |_| panic!("already tried")));
        assert!(!authorizer(client).decide(dir, remounted, |_| None));
        assert!(authorizer(client).decide(dir, remounted, |_| Some(true)));
    }

    #[test]
    fn an_in_flight_page_or_count_cannot_outlive_the_index_or_acl_it_checked() {
        use crate::file_index::{IndexState, VolumeIndex};
        use crate::volume_indices::handle_from;
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        let handle = handle_from(index);
        let begin = || {
            let mut request = authorizer(None);
            request.volumes.extend(RequestVolume::capture(&handle));
            let parent = handle.read().dir_security(5);
            request.local.insert(r"C:\".into(), (parent, true));
            assert!(request.is_allowed(r"C:\", parent));
            assert!(request.validate().is_ok());
            request
        };
        let before = begin();
        handle.write().note_scope_change(5);
        assert!(before.validate().is_err());
        let before = begin();
        handle.write().acl_epoch = crate::file_index::next_acl_epoch();
        assert!(before.validate().is_err());
        let mut before = begin();
        handle.write().clear();
        assert!(before.validate().is_err());
        assert!(!before.is_allowed(r"C:\", handle.read().dir_security(5)));
    }

    #[test]
    fn without_a_client_identity_decisions_stay_in_the_request() {
        let mut first = authorizer(None);
        assert!(first.decide(r"C:\Data", security(1), |_| Some(true)));
        assert!(first.decide(r"C:\Data", security(1), |_| panic!(
            "request-local decision"
        )));

        let mut checks = 0;
        authorizer(None).decide(r"C:\Data", security(1), |_| {
            checks += 1;
            Some(true)
        });
        assert_eq!(checks, 1);
    }
}
