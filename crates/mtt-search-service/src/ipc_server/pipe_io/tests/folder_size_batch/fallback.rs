//! An unresolved batch slot is retried by the app using FolderSize.

use super::{request, DenyRead, EndpointFixture, SearchRequest, SearchResponse};

#[test]
fn single_retry_cannot_serve_an_index_from_another_volume() {
    let fixture = EndpointFixture::new();
    fixture.index.write().volume_serial ^= 1;
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[1].is_none()
    ));
    assert!(matches!(
        fixture.folder_size_when_ready("restricted", Ok(())),
        SearchResponse::Error(error) if error == "Directory identity changed; index refresh pending"
    ));
}

#[test]
fn a_live_entry_prevents_caching_an_empty_index_summary() {
    let fixture = EndpointFixture::new();
    let mut index = fixture.index.write();
    let parent = index
        .resolve_path_to_frn(&fixture.path("restricted"))
        .unwrap();
    index.remove_record(fixture.hidden_frn);
    drop(index);
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[1].is_none()
    ));
    assert!(matches!(
        fixture.folder_size_when_ready("restricted", Ok(())),
        SearchResponse::Error(error) if error == "Live path validation failed"
    ));
    {
        let mut index = fixture.index.write();
        assert!(index.insert_record(fixture.hidden_frn, "hidden.bin", parent, false, false));
        assert!(index.repair_zero_size(fixture.hidden_frn, 53, std::time::Instant::now()));
    }
    assert!(matches!(
        fixture.when_ready(|| request(&fixture), Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots[1].is_some_and(|size| size.bytes == 53)
    ));
}

fn renamed_tree() -> EndpointFixture {
    let fixture = EndpointFixture::with_children(&["open".into()]);
    {
        let mut index = fixture.index.write();
        index.security_ids_seeded = true;
        let parent = index.resolve_path_to_frn(&fixture.path("open")).unwrap();
        let child = index
            .resolve_path_to_frn(&fixture.path("restricted"))
            .unwrap();
        assert!(index.move_record(child, "inner", parent, true, false));
    }
    std::fs::rename(fixture.path("restricted"), fixture.path(r"open\inner")).unwrap();
    std::fs::rename(fixture.path("open"), fixture.path("renamed")).unwrap();
    fixture
}

#[test]
fn a_renamed_folder_must_not_reuse_permissions_checked_at_its_old_path() {
    let fixture = renamed_tree();
    let deny = DenyRead::new(&fixture.root, r"renamed\inner");
    assert!(matches!(
        fixture.when_ready(|| SearchRequest::FolderSizeBatch {
            parent: fixture.root.path().to_str().unwrap().into(),
            names: vec!["renamed".into()],
        }, Ok(())),
        SearchResponse::FolderSizeBatch(slots) if slots == [None]
    ));
    assert!(matches!(
        fixture.folder_size_when_ready("renamed", Ok(())),
        SearchResponse::FolderSize {
            total_size: 17,
            file_count: 1,
            folder_count: 1,
            ..
        }
    ));
    drop(deny);
    assert!(matches!(
        fixture.folder_size_when_ready("renamed", Ok(())),
        SearchResponse::FolderSize {
            total_size: 70,
            file_count: 2,
            folder_count: 1,
            ..
        }
    ));
}

#[test]
fn a_renamed_empty_folder_does_not_recover_stale_totals_by_id() {
    let fixture = EndpointFixture::new();
    std::fs::rename(fixture.path("restricted"), fixture.path("renamed")).unwrap();
    std::fs::rename(
        fixture.path(r"renamed\hidden.bin"),
        fixture.path("moved.bin"),
    )
    .unwrap();
    assert!(matches!(
        fixture.folder_size_when_ready("renamed", Ok(())),
        SearchResponse::FolderSize {
            total_size: 0,
            file_count: 0,
            folder_count: 0,
            ..
        }
    ));
}

#[test]
fn a_replacement_inside_a_renamed_tree_cannot_authorize_the_old_contents() {
    let fixture = renamed_tree();
    // The old inner directory has moved out and is denied. Its replacement
    // under the new name of the parent is listable, but has a different ID.
    std::fs::rename(fixture.path(r"renamed\inner"), fixture.path("restricted")).unwrap();
    let _deny = DenyRead::new(&fixture.root, "restricted");
    std::fs::create_dir(fixture.path(r"renamed\inner")).unwrap();
    assert!(matches!(
        fixture.folder_size_when_ready("renamed", Ok(())),
        SearchResponse::FolderSize {
            total_size: 17,
            file_count: 1,
            folder_count: 1,
            ..
        }
    ));
}
