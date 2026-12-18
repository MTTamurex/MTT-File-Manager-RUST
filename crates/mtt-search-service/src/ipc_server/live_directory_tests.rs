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
    assert_eq!(
        file_index_to_frn(0x1234_5678, 0x9ABC_DEF0),
        0x0000_5678_9ABC_DEF0
    );
}

#[test]
fn live_fallback_accepts_only_absolute_drive_paths() {
    assert!(is_absolute_drive_path(r"C:\data"));
    assert!(is_absolute_drive_path("d:/data"));
    assert!(!is_absolute_drive_path("C:relative"));
    assert!(!is_absolute_drive_path(r"\\server\share"));
    assert!(!is_absolute_drive_path(""));
}

#[test]
fn live_listing_observes_current_contents() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "mtt-folder-size-empty-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir(&path).unwrap();

    assert_eq!(
        live_directory_listing(path.to_str().unwrap()),
        Ok(Listing::Empty)
    );
    std::fs::write(path.join("present.txt"), b"present").unwrap();
    assert_eq!(
        live_directory_listing(path.to_str().unwrap()),
        Ok(Listing::NonEmpty)
    );

    std::fs::remove_dir_all(path).unwrap();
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
