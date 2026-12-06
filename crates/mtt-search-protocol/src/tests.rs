use super::*;

#[test]
fn test_roundtrip_request() {
    let cursor = SearchCursor {
        drive: 'D',
        after_frn: 50,
    };
    let filter = SearchFilter {
        is_dir: Some(false),
        extensions: vec!["mp4".to_string()],
        drive: Some('D'),
        min_size: Some(1),
        max_size: None,
    };
    let req = SearchRequest::Query {
        text: "test.txt".to_string(),
        filter: filter.clone(),
        cursor: Some(cursor),
        limit: 100,
    };
    let encoded = encode_message(&req).unwrap();
    // Skip 4-byte length prefix
    let decoded: SearchRequest = decode_message(&encoded[4..]).unwrap();
    match decoded {
        SearchRequest::Query {
            text,
            filter: decoded_filter,
            cursor: decoded_cursor,
            limit,
        } => {
            assert_eq!(text, "test.txt");
            assert_eq!(decoded_filter, filter);
            assert_eq!(decoded_cursor, Some(cursor));
            assert_eq!(limit, 100);
        }
        _ => panic!("unexpected variant"),
    }
}

#[test]
fn test_roundtrip_response() {
    let resp = SearchResponse::Results {
        items: vec![SearchResultItem {
            name: "hello.rs".to_string(),
            full_path: r"C:\projects\hello.rs".to_string(),
            is_dir: false,
            size: 1024,
        }],
        next_cursor: Some(SearchCursor {
            drive: 'C',
            after_frn: 7,
        }),
    };
    let encoded = encode_message(&resp).unwrap();
    let decoded: SearchResponse = decode_message(&encoded[4..]).unwrap();
    let SearchResponse::Results { items, next_cursor } = decoded else {
        panic!("unexpected variant");
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].name, "hello.rs");
    assert_eq!(next_cursor.map(|cursor| cursor.after_frn), Some(7));
}

#[test]
fn cursor_with_invalid_drive_is_rejected() {
    let req = SearchRequest::Query {
        text: "a".to_string(),
        filter: SearchFilter::default(),
        cursor: Some(SearchCursor {
            drive: '7',
            after_frn: 0,
        }),
        limit: 10,
    };
    assert!(req.validate().is_err());
}

#[test]
fn oversized_or_invalid_filters_are_rejected() {
    let with_filter = |filter| SearchRequest::CountMatches {
        text: "a".to_string(),
        filter,
    };
    assert!(with_filter(SearchFilter {
        extensions: vec!["x".to_string(); MAX_FILTER_EXTENSIONS + 1],
        ..Default::default()
    })
    .validate()
    .is_err());
    assert!(with_filter(SearchFilter {
        drive: Some('1'),
        ..Default::default()
    })
    .validate()
    .is_err());
    assert!(with_filter(SearchFilter::default()).validate().is_ok());
}

#[test]
fn test_roundtrip_match_count() {
    let req = SearchRequest::CountMatches {
        text: "report".to_string(),
        filter: SearchFilter::default(),
    };
    let encoded = encode_message(&req).unwrap();
    let decoded: SearchRequest = decode_message(&encoded[4..]).unwrap();
    assert!(matches!(decoded, SearchRequest::CountMatches { text, .. } if text == "report"));
    assert!(SearchRequest::CountMatches {
        text: "a".repeat(MAX_QUERY_TEXT_LEN + 1),
        filter: SearchFilter::default(),
    }
    .validate()
    .is_err());

    let resp = SearchResponse::MatchCount {
        total: 12,
        complete: true,
    };
    let encoded = encode_message(&resp).unwrap();
    let decoded: SearchResponse = decode_message(&encoded[4..]).unwrap();
    assert!(matches!(
        decoded,
        SearchResponse::MatchCount {
            total: 12,
            complete: true
        }
    ));
}

#[test]
fn test_ping_pong() {
    let req = SearchRequest::Ping;
    let encoded = encode_message(&req).unwrap();
    let decoded: SearchRequest = decode_message(&encoded[4..]).unwrap();
    assert!(matches!(decoded, SearchRequest::Ping));

    let resp = SearchResponse::Pong;
    let encoded = encode_message(&resp).unwrap();
    let decoded: SearchResponse = decode_message(&encoded[4..]).unwrap();
    assert!(matches!(decoded, SearchResponse::Pong));
}

#[test]
fn test_roundtrip_folder_size_response() {
    let resp = SearchResponse::FolderSize {
        path: r"C:\projects".to_string(),
        total_size: 4_096,
        file_count: 12,
        folder_count: 3,
    };
    let encoded = encode_message(&resp).unwrap();
    let decoded: SearchResponse = decode_message(&encoded[4..]).unwrap();

    let SearchResponse::FolderSize {
        path,
        total_size,
        file_count,
        folder_count,
    } = decoded
    else {
        panic!("unexpected variant");
    };

    assert_eq!(path, r"C:\projects");
    assert_eq!(total_size, 4_096);
    assert_eq!(file_count, 12);
    assert_eq!(folder_count, 3);
}

#[test]
fn test_roundtrip_disk_analysis() {
    let req = SearchRequest::DiskAnalysis { drive_letter: 'D' };
    let encoded = encode_message(&req).unwrap();
    let decoded: SearchRequest = decode_message(&encoded[4..]).unwrap();
    assert!(matches!(
        decoded,
        SearchRequest::DiskAnalysis { drive_letter: 'D' }
    ));

    let resp = SearchResponse::DiskAnalysis(Box::new(DiskAnalysisSnapshot {
        restricted: Default::default(),
        drive_letter: 'D',
        records: vec![DiskAnalysisRecord {
            frn: 5,
            parent_frn: 5,
            name: String::new(),
            size: 0,
            allocated_size: 0,
            is_dir: true,
            is_reparse: false,
        }],
    }));
    let encoded = encode_message(&resp).unwrap();
    let decoded: SearchResponse = decode_message(&encoded[4..]).unwrap();
    let SearchResponse::DiskAnalysis(snapshot) = decoded else {
        panic!("unexpected variant");
    };
    assert_eq!(snapshot.drive_letter, 'D');
    assert_eq!(snapshot.records.len(), 1);
    snapshot.validate().unwrap();
}

#[test]
fn disk_analysis_validate_rejects_excess_records() {
    assert!(validate_disk_analysis_record_count(MAX_DISK_ANALYSIS_RECORDS).is_ok());
    assert!(validate_disk_analysis_record_count(MAX_DISK_ANALYSIS_RECORDS + 1).is_err());

    let snapshot = DiskAnalysisSnapshot {
        restricted: Default::default(),
        drive_letter: 'C',
        records: Vec::new(),
    };
    assert!(snapshot.validate().is_ok());

    let bad_letter = DiskAnalysisSnapshot {
        restricted: Default::default(),
        drive_letter: '7',
        records: Vec::new(),
    };
    assert!(bad_letter.validate().is_err());
}

#[test]
fn regex_requests_leave_existing_wire_discriminants_unchanged() {
    let requests = [
        (
            0u32,
            SearchRequest::Query {
                text: "file".into(),
                filter: SearchFilter::default(),
                cursor: None,
                limit: 10,
            },
        ),
        (
            8,
            SearchRequest::CountMatches {
                text: "file".into(),
                filter: SearchFilter::default(),
            },
        ),
        (
            9,
            SearchRequest::RegexQuery {
                text: r"\.txt$".into(),
                filter: SearchFilter::default(),
                cursor: None,
                limit: 10,
            },
        ),
        (
            10,
            SearchRequest::CountRegexMatches {
                text: r"\.txt$".into(),
                filter: SearchFilter::default(),
            },
        ),
        (
            11,
            SearchRequest::SubtreeQuery {
                text: "file".into(),
                root: r"C:\Users\user\Documents".into(),
                filter: SearchFilter::default(),
                cursor: None,
                limit: 10,
            },
        ),
    ];
    let requests = requests.into_iter().chain([
        (12, SearchRequest::GetIndexingDrives),
        (
            13,
            SearchRequest::SetIndexingDrives {
                selection: IndexingDriveSelection::all(false).with_drive('C', true),
            },
        ),
    ]);
    for (discriminant, request) in requests {
        let frame = encode_message(&request).unwrap();
        assert_eq!(&frame[4..8], &discriminant.to_le_bytes());
        decode_message::<SearchRequest>(&frame[4..])
            .unwrap()
            .validate()
            .unwrap();
    }
}

/// Deterministic pseudo-random generator (SplitMix64) so the robustness
/// sweep below is reproducible and runs inside `cargo test` without a
/// nightly libFuzzer target.
struct SplitMix64(u64);
impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn fill(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let bytes = self.next_u64().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }
}

/// SEC-L1 robustness: `decode_message::<SearchRequest>` composed with
/// `validate()` must never panic, over-allocate, or hang on hostile input.
/// Covers truncated valid encodings, random bytes, inflated internal
/// lengths, trailing bytes, and sizes from zero up to 64 KiB.
#[test]
fn fuzz_decode_and_validate_search_request_never_panics() {
    let mut rng = SplitMix64(0x0DDB_1A5E_5EED_1234);

    // A set of valid encodings to derive truncated / trailing-byte mutants.
    let seeds = [
        SearchRequest::Ping,
        SearchRequest::GetStatus,
        SearchRequest::WarmIndex,
        SearchRequest::Query {
            text: "a".repeat(300),
            filter: SearchFilter {
                extensions: vec!["mkv".to_string(); 4],
                ..Default::default()
            },
            cursor: Some(SearchCursor {
                drive: 'C',
                after_frn: 123,
            }),
            limit: 999,
        },
        SearchRequest::CountMatches {
            text: "a".repeat(30),
            filter: SearchFilter::default(),
        },
        SearchRequest::CheckPathsModified {
            paths: vec!["C:/x".to_string(); 8],
            threshold_secs: 42,
        },
        SearchRequest::FolderSize {
            path: r"C:\projects".to_string(),
        },
        SearchRequest::GetDriveHealth {
            drive_letter: 'C',
            background: true,
        },
        SearchRequest::DiskAnalysis { drive_letter: 'C' },
    ];
    let seed_payloads: Vec<Vec<u8>> = seeds
        .iter()
        .map(|req| {
            let framed = encode_message(req).unwrap();
            framed[4..].to_vec() // strip the length prefix; decode takes raw payload
        })
        .collect();

    let try_decode = |bytes: &[u8]| {
        if let Ok(req) = decode_message::<SearchRequest>(bytes) {
            // Validation must also be panic-free on anything that decodes.
            let _ = req.validate();
        }
    };

    for _ in 0..20_000 {
        match rng.next_u64() % 4 {
            // Pure random bytes, size 0..=64 KiB (log-ish distribution).
            0 => {
                let len = (rng.next_u64() as usize) % (64 * 1024 + 1);
                let mut buf = vec![0u8; len];
                rng.fill(&mut buf);
                try_decode(&buf);
            }
            // Truncated valid payload.
            1 => {
                let seed = &seed_payloads[(rng.next_u64() as usize) % seed_payloads.len()];
                let cut = if seed.is_empty() {
                    0
                } else {
                    (rng.next_u64() as usize) % (seed.len() + 1)
                };
                try_decode(&seed[..cut]);
            }
            // Valid payload with random trailing bytes appended.
            2 => {
                let seed = &seed_payloads[(rng.next_u64() as usize) % seed_payloads.len()];
                let extra = (rng.next_u64() as usize) % 512;
                let mut buf = seed.clone();
                let start = buf.len();
                buf.resize(start + extra, 0);
                rng.fill(&mut buf[start..]);
                try_decode(&buf);
            }
            // Valid payload with a few random byte flips (invalid
            // discriminants / inflated internal lengths).
            _ => {
                let seed = &seed_payloads[(rng.next_u64() as usize) % seed_payloads.len()];
                let mut buf = seed.clone();
                if !buf.is_empty() {
                    let flips = 1 + (rng.next_u64() as usize) % 4;
                    for _ in 0..flips {
                        let idx = (rng.next_u64() as usize) % buf.len();
                        buf[idx] = rng.next_u64() as u8;
                    }
                }
                try_decode(&buf);
            }
        }
    }
}

#[test]
fn subtree_query_validates_root_and_limit() {
    let request = |root: String, limit: u32| SearchRequest::SubtreeQuery {
        text: "file".into(),
        root,
        filter: SearchFilter::default(),
        cursor: None,
        limit,
    };
    assert!(request(r"C:\Folder".into(), 10).validate().is_ok());
    assert!(request(String::new(), 10).validate().is_err());
    assert!(request("x".repeat(MAX_QUERY_TEXT_LEN + 1), 10)
        .validate()
        .is_err());
    assert!(request(r"C:\Folder".into(), MAX_RESULT_ITEMS as u32 + 1)
        .validate()
        .is_err());
}

#[test]
fn indexing_drives_messages_round_trip_and_validate_masks() {
    let state = IndexingDrivesState {
        selection: IndexingDriveSelection::all(true).with_drive('D', false),
        to_index: Some(0),
    };
    let frame = encode_message(&SearchResponse::IndexingDrives(state)).unwrap();
    let decoded: SearchResponse = decode_message(&frame[4..]).unwrap();
    decoded.validate().unwrap();
    let SearchResponse::IndexingDrives(decoded) = decoded else {
        panic!("unexpected variant");
    };
    assert_eq!(decoded, state);

    let bad = IndexingDriveSelection {
        index_by_default: true,
        exceptions: u32::MAX,
    };
    assert!(SearchRequest::SetIndexingDrives { selection: bad }
        .validate()
        .is_err());
    let bad_state = IndexingDrivesState {
        selection: IndexingDriveSelection::all(true),
        to_index: Some(u32::MAX),
    };
    assert!(SearchResponse::IndexingDrives(bad_state)
        .validate()
        .is_err());
}
