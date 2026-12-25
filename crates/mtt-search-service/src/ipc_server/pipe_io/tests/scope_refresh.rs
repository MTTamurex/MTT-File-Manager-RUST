//! The same client reads an isolated synthetic index before and after an ACL
//! change or a transient failure. No installed service or elevated token.
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;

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
