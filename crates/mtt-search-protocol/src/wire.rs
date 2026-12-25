//! The installed client and service can be upgraded independently. Keep the
//! fixed-width little-endian layout of bincode 1.3, including enum tags.
use serde::{de::DeserializeOwned, Serialize};
use serde_wincode::{Deserializer, Serializer};

/// Encode directly into a frame with a four-byte payload length.
pub fn encode_message<T: Serialize>(msg: &T) -> Result<Vec<u8>, String> {
    let mut frame = vec![0; 4];
    msg.serialize(Serializer::<_>::new(&mut frame))
        .map_err(|e| format!("serialization failed: {e}"))?;
    let len = u32::try_from(frame.len() - 4).map_err(|_| "message too large")?;
    frame[..4].copy_from_slice(&len.to_le_bytes());
    Ok(frame)
}

/// The transport has already checked and removed the length prefix. Give the
/// decoder just that slice and require exactly one complete message.
pub fn decode_message<T: DeserializeOwned>(mut data: &[u8]) -> Result<T, String> {
    let message = T::deserialize(Deserializer::<_>::new(&mut data))
        .map_err(|e| format!("deserialization failed: {e}"))?;
    if !data.is_empty() {
        return Err("deserialization failed: trailing bytes".into());
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FolderMeasurement, SearchRequest, SearchResponse};

    // Frames from the previous fixed-integer encoder. Check both directions
    // independently of the current encoder's round-trip behavior.
    #[test]
    fn legacy_folder_batch_with_unicode_names() {
        let frame = b"\x28\0\0\0\x0e\0\0\0\x03\0\0\0\0\0\0\0C:\\\x01\0\0\0\0\0\0\0\x09\0\0\0\0\0\0\0folder-\xc3\xa9";
        let request = SearchRequest::FolderSizeBatch {
            parent: r"C:\".into(),
            names: vec!["folder-é".into()],
        };
        assert_eq!(encode_message(&request).unwrap(), frame);
        let decoded = decode_message::<SearchRequest>(&frame[4..]).unwrap();
        assert!(
            matches!(decoded, SearchRequest::FolderSizeBatch { parent, names }
            if parent == r"C:\" && names == ["folder-é"])
        );
    }

    #[test]
    fn legacy_nullable_measurements_and_wide_counts() {
        let frame = b"\x26\0\0\0\x0b\0\0\0\x02\0\0\0\0\0\0\0\0\x01\
            \x01\x02\x03\x04\x05\x06\x07\x08\x02\0\0\0\0\0\0\0\x03\0\0\0\0\0\0\0";
        let slots = vec![
            None,
            Some(FolderMeasurement {
                bytes: 0x0807060504030201,
                files: 2,
                folders: 3,
            }),
        ];
        let response = SearchResponse::FolderSizeBatch(slots.clone());
        assert_eq!(encode_message(&response).unwrap(), frame);
        let decoded = decode_message::<SearchResponse>(&frame[4..]).unwrap();
        assert!(matches!(decoded, SearchResponse::FolderSizeBatch(actual) if actual == slots));
    }

    #[test]
    fn requires_exactly_one_complete_payload() {
        let frame = encode_message(&SearchRequest::GetDriveHealth {
            drive_letter: 'D',
            background: true,
        })
        .unwrap();
        assert_eq!(frame, b"\x06\0\0\0\x06\0\0\0D\x01");
        for end in 4..frame.len() {
            assert!(decode_message::<SearchRequest>(&frame[4..end]).is_err());
        }
        for extra in [0, 1, 255] {
            let mut payload = frame[4..].to_vec();
            payload.push(extra);
            assert!(decode_message::<SearchRequest>(&payload).is_err());
        }
        assert!(
            decode_message::<SearchRequest>(b"\x05\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff").is_err()
        );
        assert!(decode_message::<SearchResponse>(b"\x06\0\0\0\x02\0\0\0\0\0\0\0x").is_err());
    }
}
