use super::{endpoint_acl::DenyRead, endpoint_fixture::EndpointFixture};
use crate::ipc_authorization::ClientIdentityError;
use mtt_search_protocol::{FolderMeasurement, SearchRequest, SearchResponse};

mod fallback;

fn request(fixture: &EndpointFixture) -> SearchRequest {
    SearchRequest::FolderSizeBatch {
        parent: fixture.root.path().to_str().unwrap().into(),
        names: vec![
            "missing".into(),
            "restricted".into(),
            "public.bin".into(),
            "open".into(),
        ],
    }
}

#[test]
fn warming_another_index_on_the_same_drive_keeps_both_scopes_available() {
    let first = EndpointFixture::new();
    let second = EndpointFixture::new();
    let _denied = DenyRead::new(&first.root, "restricted");
    let _exclusive = super::endpoint_fixture::SCOPE_CACHE.write();
    assert!(matches!(
        first.wait_for_scope(|| request(&first), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[1].is_none()
    ));
    assert!(matches!(
        second.wait_for_scope(|| request(&second), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[1].is_some()
    ));
    // No retry: rebuilding the first scope here would evict the second one.
    assert!(matches!(
        first.request_with_identity(request(&first), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[1].is_none()
    ));
}

#[test]
fn trusted_batch_returns_only_confirmed_folders_in_request_order() {
    let fixture = EndpointFixture::with_children(&["open".into()]);
    let expected = FolderMeasurement {
        bytes: 53,
        files: 1,
        folders: 0,
    };
    let open = FolderMeasurement {
        bytes: 17,
        files: 1,
        folders: 0,
    };
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots == [None, Some(expected), None, Some(open)]
    ));
    // Even before a security-change record reaches the journal reader, the
    // live probes must run with the client's current access to each child.
    let _deny = DenyRead::new(&fixture.root, "open");
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots == [None, Some(expected), None, None]
    ));
    // The list retries an unresolved slot through the individual handler.
    // Its cached scope predates the denial too.
    assert!(matches!(
        fixture.folder_size_when_ready("open", Ok(())),
        SearchResponse::Error(error) if error == "Access denied"
    ));
    fixture.index.write().journal_refresh_in_progress = true;
    assert!(matches!(
        fixture.request_with_identity(request(&fixture), Ok(())),
        SearchResponse::Error(e) if e == "Index refresh pending"
    ));
}

#[test]
fn a_replacement_and_a_newly_empty_sibling_are_checked_before_the_journal_catches_up() {
    let fixture = EndpointFixture::with_children(&["open".into()]);
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[1].is_some() && slots[3].is_some()
    ));
    // Keep the original folder alive so its FRN cannot be reused.
    std::fs::rename(fixture.path("open"), fixture.path("old")).unwrap();
    std::fs::create_dir(fixture.path("open")).unwrap();
    std::fs::rename(
        fixture.path(r"restricted\hidden.bin"),
        fixture.path(r"open\file.bin"),
    )
    .unwrap();
    let empty = FolderMeasurement {
        bytes: 0,
        files: 0,
        folders: 0,
    };
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots == [None, Some(empty), None, None]
    ));
    fixture.index.write().volume_serial ^= 1;
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots == [None; 4]
    ));
}

#[test]
fn replacing_the_parent_invalidates_even_a_child_that_keeps_its_file_id() {
    let fixture = EndpointFixture::with_children(&["open".into()]);
    let path = fixture.path(r"open\restricted");
    std::fs::rename(fixture.path("restricted"), &path).unwrap();
    {
        let mut index = fixture.index.write();
        let parent = index.resolve_path_to_frn(&fixture.path("open")).unwrap();
        let child = index
            .resolve_path_to_frn(&fixture.path("restricted"))
            .unwrap();
        assert!(index.move_record(child, "restricted", parent, true, false));
    }
    let batch = || SearchRequest::FolderSizeBatch {
        parent: fixture.path("open"),
        names: vec!["restricted".into()],
    };
    assert!(matches!(
        fixture.when_ready(batch, Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[0].is_some_and(|size| size.bytes == 53)
    ));
    std::fs::rename(fixture.path("open"), fixture.path("old")).unwrap();
    std::fs::create_dir(fixture.path("open")).unwrap();
    std::fs::rename(fixture.path(r"old\restricted"), &path).unwrap();
    assert!(matches!(
        fixture.when_ready(batch, Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots == [None]
    ));
}

fn with_nested_directory() -> (EndpointFixture, u64) {
    let fixture = EndpointFixture::with_children(&["open".into()]);
    let nested = r"open\inner";
    std::fs::create_dir(fixture.root.path().join(nested)).unwrap();
    let inner = fixture.hidden_frn + 100;
    {
        let mut index = fixture.index.write();
        // Use the temporary directory's ACLs for the synthetic directory IDs.
        index.security_ids_seeded = true;
        let open = index.resolve_path_to_frn(&fixture.path("open")).unwrap();
        assert!(index.insert_record(inner, "inner", open, true, false));
        assert!(index.insert_record(inner + 1, "file.bin", inner, false, false));
        index.records.get_mut(&(inner + 1)).unwrap().size = 23;
    }
    (fixture, inner)
}

#[test]
fn repairing_an_unindexed_parent_rechecks_previously_unreachable_descendants() {
    let (fixture, inner) = with_nested_directory();
    let _denied = DenyRead::new(&fixture.root, r"open\inner");
    // A gap in the synthetic index leaves the inner folder outside the scope
    // walk even though its file already contributes to the orphan's totals.
    {
        let mut index = fixture.index.write();
        let open = index.records.get(&inner).unwrap().parent_ref;
        index.remove_record(open);
    }
    assert!(matches!(
        fixture.folder_size_when_ready("open", Ok(())),
        SearchResponse::FolderSize {
            total_size: 17,
            file_count: 1,
            folder_count: 1,
            ..
        }
    ));
    let expected = FolderMeasurement {
        bytes: 17,
        files: 1,
        folders: 1,
    };
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[3] == Some(expected)
    ));
}

#[test]
fn nested_access_changes_take_effect_between_batches_of_the_same_parent() {
    let (fixture, inner) = with_nested_directory();
    let check = |bytes, files| {
        let expected = FolderMeasurement {
            bytes,
            files,
            folders: 1,
        };
        assert!(matches!(
            fixture.when_ready(|| request(&fixture), Ok(())),
            SearchResponse::FolderSizeBatch(slots) if slots[3] == Some(expected)
        ));
    };
    // Another denial keeps the scope nonempty even while `inner` is allowed.
    let _denied_sibling = DenyRead::new(&fixture.root, "restricted");
    check(40, 2);
    let denied = DenyRead::new(&fixture.root, r"open\inner");
    fixture.index.write().note_scope_change(inner);
    check(17, 1);
    check(17, 1);
    drop(denied);
    fixture.index.write().note_scope_change(inner);
    check(40, 2);
}

#[test]
fn batch_does_not_expose_denied_children_or_accept_parent_only_authorization() {
    let fixture = EndpointFixture::with_children(&["open".into()]);
    let _deny = DenyRead::new(&fixture.root, "restricted");
    let open = FolderMeasurement {
        bytes: 17,
        files: 1,
        folders: 0,
    };
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots == [None, None, None, Some(open)]
    ));
    for identity in [
        ClientIdentityError::Rejected("foreign".into()),
        ClientIdentityError::Unavailable("unknown".into()),
    ] {
        assert!(matches!(
            fixture.request_with_identity(request(&fixture), Err(identity)),
            SearchResponse::Error(e) if e == "Authorization failed"
        ));
    }
}

/// Includes fixture setup for each connection and the opening exchange for
/// sessions. Run in release mode, alone, with --ignored --nocapture.
#[test]
#[ignore = "local timing comparison, not a CI performance threshold"]
fn compare_folder_size_ipc() {
    use mtt_search_protocol::MAX_FOLDER_SIZE_BATCH;
    use std::time::Instant;

    let names: Vec<_> = (0..100).map(|i| format!("folder{i}")).collect();
    let fixture = EndpointFixture::with_children(&names);
    fixture.index.read().warm_totals();
    assert!(matches!(
        fixture.folder_size_when_ready("", Ok(())),
        SearchResponse::FolderSize { .. }
    ));
    let parent = fixture.root.path().to_str().unwrap();
    let expected = FolderMeasurement {
        bytes: 17,
        files: 1,
        folders: 0,
    };
    let mut singles = Vec::new();
    let mut batches = Vec::new();
    let mut sessions = Vec::new();
    let mut single_handler = Vec::new();
    let mut batch_handler = Vec::new();
    for round in 0..7 {
        let before = fixture.handler_time();
        let start = Instant::now();
        for name in &names {
            let req = SearchRequest::FolderSize {
                path: fixture.path(name),
            };
            assert!(matches!(
                fixture.request_with_identity(req, Ok(())),
                SearchResponse::FolderSize {
                    total_size: 17,
                    file_count: 1,
                    folder_count: 0,
                    ..
                }
            ));
        }
        singles.push(start.elapsed());
        let middle = fixture.handler_time();
        single_handler.push(middle - before);
        // Alternate the order so neither mode always runs on the hotter data.
        for reuse in [round % 2 == 0, round % 2 != 0] {
            let before = fixture.handler_time();
            let start = Instant::now();
            let mut session = reuse.then(|| super::folder_size_session::Session::open(&fixture));
            for chunk in names.chunks(MAX_FOLDER_SIZE_BATCH) {
                let req = SearchRequest::FolderSizeBatch {
                    parent: parent.into(),
                    names: chunk.to_vec(),
                };
                let response = match &mut session {
                    Some(pipe) => pipe.request(req),
                    None => fixture.request_with_identity(req, Ok(())),
                };
                assert!(matches!(response,
                    SearchResponse::FolderSizeBatch(slots) if slots == vec![Some(expected); chunk.len()]));
            }
            if let Some(session) = session {
                session.close();
                sessions.push(start.elapsed());
            } else {
                batches.push(start.elapsed());
                // A session's handler includes time waiting for the client.
                // Only one-shot handler times isolate the backend work here.
                batch_handler.push(fixture.handler_time() - before);
            }
        }
    }
    singles.sort();
    batches.sort();
    sessions.sort();
    single_handler.sort();
    batch_handler.sort();
    println!(
        "Handler median for 100 folders: single={:?} batch={:?}",
        single_handler[3], batch_handler[3]
    );
    println!(
        "IPC median for 100 folders: single={:?} batch={:?} session={:?}",
        singles[3], batches[3], sessions[3]
    );
}
