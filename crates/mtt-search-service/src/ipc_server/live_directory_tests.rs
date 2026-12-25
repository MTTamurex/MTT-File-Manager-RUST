use super::*;

fn live(frn: u64, is_reparse: bool, listing: Listing) -> LiveDirectory {
    LiveDirectory {
        frn,
        serial: 1,
        is_reparse,
        listing,
    }
}

fn denied(message: &str) -> LiveCheckError {
    LiveCheckError {
        message: message.to_string(),
        access_denied: true,
    }
}

#[test]
fn inspection_prefers_service_context() {
    let client_called = std::cell::Cell::new(false);
    let inspection = inspect_with_fallback(
        || Ok(live(10, false, Listing::NonEmpty)),
        || {
            client_called.set(true);
            Err(LiveCheckError::other("client fallback must not run"))
        },
    )
    .unwrap();

    assert_eq!(inspection, live(10, false, Listing::NonEmpty));
    assert!(!client_called.get());
}

#[test]
fn inspection_retries_as_client() {
    let inspection = inspect_with_fallback(
        || Err(denied("service access denied")),
        || Ok(live(20, true, Listing::NonEmpty)),
    )
    .unwrap();

    assert_eq!(inspection, live(20, true, Listing::NonEmpty));
}

#[test]
fn denied_service_listing_retries_as_client() {
    let inspection = inspect_with_fallback(
        || Ok(live(30, false, Listing::Denied)),
        || Ok(live(30, false, Listing::Empty)),
    )
    .unwrap();

    assert_eq!(inspection.listing, Listing::Empty);
}

#[test]
fn denied_listing_in_both_contexts_keeps_identity() {
    let inspection = inspect_with_fallback(
        || Ok(live(40, true, Listing::Denied)),
        || Err(denied("client access denied")),
    )
    .unwrap();

    assert_eq!(inspection, live(40, true, Listing::Denied));
}

#[test]
fn failure_is_access_denied_only_when_both_contexts_are_denied() {
    let both = inspect_with_fallback(
        || Err(denied("service access denied")),
        || Err(denied("client access denied")),
    )
    .unwrap_err();
    assert!(both.access_denied);
    assert!(both.message.contains("service access denied"));
    assert!(both.message.contains("client access denied"));

    let mixed = inspect_with_fallback(
        || Err(denied("service access denied")),
        || Err(LiveCheckError::other("client sharing violation")),
    )
    .unwrap_err();
    assert!(!mixed.access_denied);
}

#[test]
fn permission_denied_listing_is_reported_as_denied() {
    let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert_eq!(listing_from_io(Err(error)), Ok(Listing::Denied));

    let error = std::io::Error::from(std::io::ErrorKind::NotFound);
    assert!(listing_from_io(Err(error)).is_err());
}

#[test]
fn file_index_to_frn_strips_sequence_number() {
    let id = DirectoryIdentity {
        file_id: 0x1234_5678_9ABC_DEF0,
        serial: 1,
    };
    assert!(id.matches(0x0000_5678_9ABC_DEF0, 1));
}

fn test_volume(path: &str) -> IndexedVolume {
    let mut index = crate::file_index::VolumeIndex::empty(path.chars().next().unwrap());
    index.volume_id = IndexedVolume::test_root(path);
    IndexedVolume::of(&index)
}

#[test]
fn live_fallback_accepts_only_absolute_drive_paths() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().to_str().unwrap();
    let volume = test_volume(path);
    assert!(inspect(&volume, path).is_ok());
    assert!(inspect(&volume, &path.replace('\\', "/")).is_ok());
    for invalid in [
        "C:relative",
        r"\\server\share",
        "",
        r"C:\..\folder",
        "C:\\folder\0file",
    ] {
        assert!(inspect(&volume, invalid).is_err());
    }
}

#[test]
fn live_listing_observes_current_contents() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().to_str().unwrap();
    let volume = test_volume(path);
    let first = inspect(&volume, path).unwrap();
    assert_eq!(first.listing, Listing::Empty);
    std::fs::write(temp.path().join("present.txt"), b"present").unwrap();
    assert_eq!(
        inspect(&volume, path).unwrap(),
        LiveDirectory {
            listing: Listing::NonEmpty,
            ..first
        }
    );
}

#[test]
fn listing_and_identity_stay_together_during_a_replacement() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("directory");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("present.txt"), b"present").unwrap();
    let name = path.to_str().unwrap();
    let volume = test_volume(name);
    let opened = volume.open_path(name, FILE_LIST_DIRECTORY.0).unwrap();
    let id = DirectoryIdentity::read(&opened).unwrap();
    std::fs::rename(&path, temp.path().join("moved")).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(!directory_listing::is_empty(&opened).unwrap());
    let replacement = inspect(&volume, name).unwrap();
    assert_eq!(replacement.listing, Listing::Empty);
    assert!(!id.matches(replacement.frn, replacement.serial));
}

#[test]
fn a_junction_reports_only_the_link_and_cannot_supply_a_redirected_subtree() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(temp.path().join("target").join("child")).unwrap();
    let result = std::process::Command::new("cmd.exe")
        .current_dir(temp.path())
        .args(["/D", "/C", "mklink", "/J", "link", "target"])
        .output()
        .unwrap();
    assert!(result.status.success());
    let link = temp.path().join("link");
    let name = link.to_str().unwrap();
    let volume = test_volume(name);
    let target = inspect(&volume, temp.path().join("target").to_str().unwrap()).unwrap();
    assert_eq!(target.listing, Listing::NonEmpty);
    let junction = inspect(&volume, name).unwrap();
    assert!(junction.is_reparse);
    assert_ne!(junction.frn, target.frn);
    assert_eq!(junction.listing, Listing::Empty);
    let mut index = crate::file_index::VolumeIndex::empty(name.chars().next().unwrap());
    index.volume_id = IndexedVolume::test_root(name);
    index.volume_serial = junction.serial;
    let walker = IndexedVolume::of(&index);
    assert_eq!(walker.can_read(name, junction.frn), Some(false));
    let redirected = link.join("child");
    let redirected = redirected.to_str().unwrap();
    assert!(inspect(&volume, redirected).is_err());
    assert_eq!(walker.can_read(redirected, 123), None);

    // Knowing the target's real file reference must not let an intermediate
    // junction stand in for the original directory chain.
    index.journal_id = 1;
    let indexed = IndexedVolume::of(&index);
    let real = temp.path().join("target").join("child");
    let real = real.to_str().unwrap();
    let frn = inspect(&indexed, real).unwrap().frn;
    assert_eq!(indexed.can_read(real, frn), Some(true));
    assert_eq!(indexed.can_read(redirected, frn), None);
    assert_eq!(
        indexed.open_path(redirected, 0).unwrap_err().raw_os_error(),
        Some(windows::Win32::Foundation::ERROR_REPARSE_POINT_ENCOUNTERED.0 as i32)
    );
}

#[test]
fn denied_listing_with_matching_frn_serves_index() {
    assert_eq!(
        plan_lookup(Some(50), 1, Ok(live(50, false, Listing::Denied))),
        LiveLookup::Indexed(50)
    );
}

#[test]
fn denied_reparse_listing_is_rejected_as_access_denied() {
    for indexed in [Some(60), None] {
        assert_eq!(
            plan_lookup(indexed, 1, Ok(live(60, true, Listing::Denied))),
            LiveLookup::Rejected {
                reason: ACCESS_DENIED,
                detail: None,
            }
        );
    }
}

#[test]
fn listable_reparse_point_keeps_existing_lookup() {
    assert_eq!(
        plan_lookup(Some(70), 1, Ok(live(70, true, Listing::NonEmpty))),
        LiveLookup::Indexed(70)
    );
    assert_eq!(
        plan_lookup(None, 1, Ok(live(70, true, Listing::Empty))),
        LiveLookup::LiveFrn(live(70, true, Listing::Empty))
    );
}

#[test]
fn identity_and_emptiness_rules_are_unchanged() {
    assert_eq!(
        plan_lookup(Some(80), 1, Ok(live(81, false, Listing::Empty))),
        LiveLookup::Empty {
            frn: 81,
            replaced: Some(80),
        }
    );
    assert!(matches!(
        plan_lookup(Some(80), 1, Ok(live(81, false, Listing::Denied))),
        LiveLookup::Rejected { reason, .. } if reason.contains("index refresh pending")
    ));
    assert_eq!(
        plan_lookup(Some(80), 1, Ok(live(80, false, Listing::Empty))),
        LiveLookup::Empty {
            frn: 80,
            replaced: None,
        }
    );
}

#[test]
fn validation_errors_map_to_permanent_or_retryable_reasons() {
    let reason = |indexed, error| match plan_lookup(indexed, 1, Err(error)) {
        LiveLookup::Rejected { reason, .. } => reason,
        other => panic!("unexpected lookup {other:?}"),
    };
    assert_eq!(reason(Some(1), denied("denied")), ACCESS_DENIED);
    assert_eq!(reason(None, denied("denied")), ACCESS_DENIED);
    assert_eq!(
        reason(Some(1), LiveCheckError::other("busy")),
        "Live path validation failed"
    );
    assert_eq!(
        reason(None, LiveCheckError::other("busy")),
        "Path not found in index"
    );
}
