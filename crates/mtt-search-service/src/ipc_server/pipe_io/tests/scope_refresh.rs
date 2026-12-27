//! The same client reads an isolated synthetic index before and after an ACL
//! change or a transient failure. No installed service or elevated token.
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

use mtt_search_protocol::{encode_message, SearchRequest, SearchResponse};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY};

use super::endpoint_acl::DenyRead;
use super::endpoint_fixture::{client_connection, EndpointFixture, SCOPE_CACHE};
use super::restricted_token::without_admin_rights;
use crate::access_scope::{self, ClientToken};

fn client() -> ClientToken {
    let mut connection = client_connection();
    without_admin_rights(|| {
        connection
            .client
            .write_all(&encode_message(&SearchRequest::Ping).unwrap())
            .unwrap();
    });
    super::read_message(connection.server()).unwrap();
    let token = ClientToken::from_pipe(connection.server()).unwrap();
    assert!(!token.key.is_admin);
    token
}

fn search(fixture: &EndpointFixture, visible: bool) {
    let send = |request| fixture.request_with_identity(request, Ok(()));
    assert!(matches!(
        send(SearchRequest::Query {
            text: "hidden.bin".into(), filter: Default::default(), cursor: None, limit: 10,
        }),
        SearchResponse::Results { items, next_cursor: None } if items.len() == usize::from(visible)
    ));
    assert!(matches!(
        send(SearchRequest::CountMatches { text: "hidden.bin".into(), filter: Default::default() }),
        SearchResponse::MatchCount { total, complete: true } if total == u32::from(visible)
    ));
}

fn totals(fixture: &EndpointFixture, client: &ClientToken, visible: bool) {
    let drive = fixture.index.read().drive_letter;
    let scope = access_scope::scope_for(client, &fixture.index, drive).unwrap();
    let snapshot = crate::disk_analysis::build_snapshot(&fixture.index, &scope).unwrap();
    assert_eq!(
        snapshot.records.iter().any(|r| r.frn == fixture.hidden_frn),
        visible
    );
    let expected = if visible { 101 } else { 48 };
    assert!(matches!(
        fixture.request_with_identity(SearchRequest::FolderSize { path: fixture.path("") }, Ok(())),
        SearchResponse::FolderSize { total_size, .. } if total_size == expected
    ));
}

#[test]
fn repeated_connections_keep_the_context_but_a_restricted_token_has_its_own() {
    let first = client();
    assert!(first.key == client().key);
    let connection = super::unavailable_client::connection();
    let limited = ClientToken::from_pipe(connection.server()).unwrap();
    assert!(first.key.logon_id == limited.key.logon_id);
    assert!(first.key.modified_id != limited.key.modified_id);
    assert!(first.key != limited.key);
}

fn indexed_fixture(client: &ClientToken, children: &[String]) -> EndpointFixture {
    let fixture = EndpointFixture::with_children(children);
    let drive = {
        let mut index = fixture.index.write();
        // Enable the status path for a journaled volume without reading the MFT.
        index.journal_id = 1;
        index.security_ids_seeded = true;
        index.drive_letter
    };
    access_scope::scope_for(client, &fixture.index, drive).unwrap();
    fixture
}

fn wait_for_preparation(client: &ClientToken, fixture: &EndpointFixture) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while access_scope::scope_preparing(client, &fixture.index) {
        assert!(Instant::now() < deadline, "scope stayed unavailable");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn idle_status_renews_access_before_the_first_folder_size_batch() {
    let _exclusive = SCOPE_CACHE.write();
    let client = client();
    let fixture = indexed_fixture(&client, &[]);
    let age = |elapsed| access_scope::advance_scope_age(&client, &fixture.index, elapsed);
    age(Duration::from_secs(9 * 60));
    // A still-valid scope remains available while its replacement is built.
    assert!(!access_scope::scope_preparing(&client, &fixture.index));
    let deadline = Instant::now() + Duration::from_secs(5);
    while age(Duration::ZERO) >= Duration::from_secs(9 * 60) {
        assert!(Instant::now() < deadline, "status did not renew the scope");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Past the original ten-minute deadline, with no folder-size retry.
    age(Duration::from_secs(2 * 60));
    let request = SearchRequest::FolderSizeBatch {
        parent: fixture.root.path().to_str().unwrap().into(),
        names: vec!["restricted".into()],
    };
    assert!(matches!(
        fixture.request_with_identity(request, Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[0].is_some_and(|size| size.bytes == 53)
    ));
}

#[test]
fn idle_renewal_waits_for_a_complete_journal_before_starting() {
    let _exclusive = SCOPE_CACHE.write();
    let client = client();
    let fixture = indexed_fixture(&client, &[]);
    let age = |elapsed| access_scope::advance_scope_age(&client, &fixture.index, elapsed);
    let elapsed = Duration::from_secs(9 * 60);
    age(elapsed);
    fixture.index.write().journal_refresh_in_progress = true;
    assert!(access_scope::scope_preparing(&client, &fixture.index));
    assert!(age(Duration::ZERO) >= elapsed);

    fixture.index.write().journal_refresh_in_progress = false;
    assert!(!access_scope::scope_preparing(&client, &fixture.index));
    let deadline = Instant::now() + Duration::from_secs(5);
    while age(Duration::ZERO) >= elapsed {
        assert!(Instant::now() < deadline, "renewal did not resume");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn idle_checks_do_not_evict_valid_permissions_when_the_cache_is_full() {
    let _exclusive = SCOPE_CACHE.write();
    let client = client();
    let warm: Vec<_> = (0..8).map(|_| indexed_fixture(&client, &[])).collect();
    let extra = EndpointFixture::new();
    let drive = {
        let mut index = extra.index.write();
        index.journal_id = 1;
        index.security_ids_seeded = true;
        index.drive_letter
    };
    // Each fixture has its own index generation, even on the same test drive.
    assert!(!access_scope::scope_preparing(&client, &extra.index));
    for fixture in &warm {
        assert!(access_scope::scope_for_request(&client, &fixture.index, drive).is_ok());
    }
    // An explicit request can still claim space for the additional volume.
    assert!(access_scope::scope_for(&client, &extra.index, drive).is_ok());
    assert!(access_scope::scope_for_request(&client, &extra.index, drive).is_ok());
}

#[test]
fn status_starts_preparation_after_a_missed_renewal() {
    let _exclusive = SCOPE_CACHE.write();
    let client = client();
    let fixture = indexed_fixture(&client, &[]);
    access_scope::advance_scope_age(&client, &fixture.index, Duration::from_secs(10 * 60));
    assert!(access_scope::scope_preparing(&client, &fixture.index));
    wait_for_preparation(&client, &fixture);
    let drive = fixture.index.read().drive_letter;
    assert!(access_scope::scope_for_request(&client, &fixture.index, drive).is_ok());
}

#[test]
fn a_directory_gone_before_the_first_batch_preserves_the_permission_snapshot() {
    let _exclusive = SCOPE_CACHE.write();
    let client = client();
    let fixture = indexed_fixture(&client, &[]);
    let drive = fixture.index.read().drive_letter;
    let snapshot = || {
        let scope = access_scope::scope_for_request(&client, &fixture.index, drive).unwrap();
        let access_scope::ClientScope::Restricted(dirs, stamp) = scope else {
            panic!("expected a non-elevated client");
        };
        assert!(stamp.matches(&fixture.index.read()));
        dirs
    };
    let before = snapshot();
    let age = Duration::from_secs(9 * 60);
    access_scope::advance_scope_age(&client, &fixture.index, age);
    // The journal still lists a creation after the directory has gone away.
    let gone = fixture.hidden_frn + 1000;
    {
        let mut index = fixture.index.write();
        assert!(index.records.get(&gone).is_none());
        index.note_scope_change(gone);
    }
    let after = snapshot();
    assert!(std::ptr::eq(&*before, &*after));
    assert!(access_scope::advance_scope_age(&client, &fixture.index, Duration::ZERO) >= age);
}

#[test]
fn idle_status_catches_up_a_large_backlog_without_extending_the_deadline() {
    let _exclusive = SCOPE_CACHE.write();
    let client = client();
    let children: Vec<_> = (0..65).map(|i| format!("folder{i}")).collect();
    let fixture = indexed_fixture(&client, &children);
    let age = Duration::from_secs(5 * 60);
    access_scope::advance_scope_age(&client, &fixture.index, age);
    let drive = {
        let mut index = fixture.index.write();
        for name in children {
            let frn = index.resolve_path_to_frn(&fixture.path(&name)).unwrap();
            index.note_scope_change(frn);
        }
        index.drive_letter
    };
    // More subtrees than a foreground request can handle in one pass.
    assert!(access_scope::scope_preparing(&client, &fixture.index));
    wait_for_preparation(&client, &fixture);
    assert!(access_scope::scope_for_request(&client, &fixture.index, drive).is_ok());
    assert!(access_scope::advance_scope_age(&client, &fixture.index, Duration::ZERO) >= age);
}

#[test]
fn a_single_large_subtree_is_checked_in_the_background() {
    let _exclusive = SCOPE_CACHE.write();
    let client = client();
    let children: Vec<_> = (0..65).map(|i| format!("folder{i}")).collect();
    let fixture = indexed_fixture(&client, &children);
    let (drive, parent) = {
        let index = fixture.index.read();
        index.warm_totals();
        let parent = index.resolve_path_to_frn(&fixture.path("")).unwrap();
        (index.drive_letter, parent)
    };
    // A move or a permission edit of a whole tree has just one journal entry.
    fixture.index.write().note_scope_change(parent);
    assert!(access_scope::scope_preparing(&client, &fixture.index));
    wait_for_preparation(&client, &fixture);
    let request = || access_scope::scope_for_request(&client, &fixture.index, drive);
    assert!(request().is_ok());

    // If the user arrives first, do not walk the whole tree on the pipe.
    fixture.index.write().note_scope_change(parent);
    assert!(matches!(
        request(),
        Err(mtt_search_protocol::ACCESS_SCOPE_PREPARING)
    ));
    wait_for_preparation(&client, &fixture);
    assert!(request().is_ok());
}

#[test]
fn a_request_before_the_next_status_check_cannot_use_expired_permissions() {
    let _exclusive = SCOPE_CACHE.write();
    let client = client();
    let fixture = indexed_fixture(&client, &[]);
    let drive = fixture.index.read().drive_letter;
    access_scope::advance_scope_age(&client, &fixture.index, Duration::from_secs(10 * 60));
    assert!(matches!(
        access_scope::scope_for_request(&client, &fixture.index, drive),
        Err(mtt_search_protocol::ACCESS_SCOPE_PREPARING)
    ));
    let request = || SearchRequest::FolderSize {
        path: fixture.path(""),
    };
    assert!(matches!(
        fixture.wait_for_scope(request, Ok(())),
        SearchResponse::FolderSize {
            total_size: 101,
            ..
        }
    ));
}

#[test]
fn a_reused_directory_number_cannot_keep_an_old_live_grant() {
    let fixture = EndpointFixture::new();
    let path = fixture.path("restricted");
    let frn = fixture.index.read().resolve_path_to_frn(&path).unwrap();
    search(&fixture, true);
    let _denied = DenyRead::new(&fixture.root, "restricted");
    // A create at a reused MFT slot is a scope change. It need not carry a
    // separate security-change reason, and the new security ID is pending.
    fixture.index.write().note_scope_change(frn);
    search(&fixture, false);
}

#[test]
fn an_unavailable_directory_stays_hidden_until_an_incremental_retry_succeeds() {
    let _exclusive = SCOPE_CACHE.write();
    let fixture = EndpointFixture::new();
    let client = client();
    let path = fixture.path("restricted");
    let frn = fixture.index.read().resolve_path_to_frn(&path).unwrap();
    let lock = std::fs::File::options()
        .access_mode(FILE_LIST_DIRECTORY.0)
        .share_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .unwrap();
    search(&fixture, false);
    totals(&fixture, &client, false);
    assert!(access_scope::expire_live_retry(&client, &fixture.index).contains(&frn));
    totals(&fixture, &client, false);
    drop(lock);
    search(&fixture, true);
    // Unlike individual checks, the whole-volume scope waits for the retry.
    totals(&fixture, &client, false);
    assert!(access_scope::expire_live_retry(&client, &fixture.index).contains(&frn));
    totals(&fixture, &client, true);
    assert!(access_scope::expire_live_retry(&client, &fixture.index).is_empty());
}

#[test]
fn journaled_acl_revocation_and_restoration_reach_every_warm_cache() {
    let _exclusive = SCOPE_CACHE.write();
    let fixture = EndpointFixture::new();
    let client = client();
    let change = || {
        let mut index = fixture.index.write();
        let frn = index
            .resolve_path_to_frn(&fixture.path("restricted"))
            .unwrap();
        index.acl_epoch = crate::file_index::next_acl_epoch();
        index.note_scope_change(frn);
    };
    search(&fixture, true);
    totals(&fixture, &client, true);
    let deny = DenyRead::new(&fixture.root, "restricted");
    change();
    search(&fixture, false);
    totals(&fixture, &client, false);
    assert!(access_scope::expire_live_retry(&client, &fixture.index).is_empty());
    drop(deny);
    change();
    search(&fixture, true);
    totals(&fixture, &client, true);
}
