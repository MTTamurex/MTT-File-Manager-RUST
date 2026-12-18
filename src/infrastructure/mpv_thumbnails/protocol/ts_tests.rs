use super::*;

#[test]
fn both_probe_stages_require_a_ts_path() {
    for operation in [Operation::TsClassify, Operation::TsMetadata] {
        let mut request = Request {
            id: 1,
            operation,
            budget_ms: 3000,
            path: r"C:\Videos\clip.mp4".into(),
        };
        let mut bytes = Vec::new();
        assert!(write_request(&mut bytes, &request).is_err());
        request.path = r"C:\Videos\clip.TS".into();
        write_request(&mut bytes, &request).unwrap();
        let decoded = read_request(&mut bytes.as_slice()).unwrap().unwrap();
        assert_eq!(decoded.operation, operation);
    }
}

#[test]
fn ts_classification_has_a_distinct_bounded_response() {
    for video in [true, false] {
        let mut bytes = Vec::new();
        write_response(&mut bytes, 1, &Ok(Output::Classification(video))).unwrap();
        assert!(matches!(
            read_response(&mut bytes.as_slice(), 1, Operation::TsClassify).unwrap(),
            Ok(Output::Classification(value)) if value == video
        ));
        assert!(read_response(&mut bytes.as_slice(), 1, Operation::TsMetadata).is_err());
        bytes[32] = 2;
        assert!(read_response(&mut bytes.as_slice(), 1, Operation::TsClassify).is_err());
    }
}

#[test]
fn metadata_is_bound_to_ts_requests_and_has_a_small_payload_limit() {
    let mut reply = Vec::new();
    let info = StreamMetadata {
        width: Some(640),
        ..Default::default()
    };
    write_response(&mut reply, 1, &Ok(Output::Metadata(info))).unwrap();
    for other in [Operation::Thumbnail(256), Operation::TsClassify] {
        assert!(read_response(&mut reply.as_slice(), 1, other).is_err());
    }
    let Output::Metadata(value) = read_response(&mut reply.as_slice(), 1, Operation::TsMetadata)
        .unwrap()
        .unwrap()
    else {
        panic!("expected metadata")
    };
    assert_eq!(value.width, Some(640));
    reply[28..32].copy_from_slice(&(MAX_METADATA_BYTES as u32 + 1).to_le_bytes());
    assert_eq!(
        read_response(&mut reply.as_slice(), 1, Operation::TsMetadata)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
}
