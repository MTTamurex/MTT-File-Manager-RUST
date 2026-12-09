use super::{compute, compute_from, hex, Algorithm, CHUNK};
use std::sync::atomic::AtomicBool;

fn hash(data: &[u8], algorithm: Algorithm) -> String {
    let mut reader = std::io::Cursor::new(data.to_vec());
    compute_from(&mut reader, algorithm, &AtomicBool::new(false), &mut |_| {})
        .expect("hash")
        .expect("not cancelled")
}

#[test]
fn known_vectors_for_abc() {
    let cases = [
        (Algorithm::Md5, "900150983cd24fb0d6963f7d28e17f72"),
        (Algorithm::Sha1, "a9993e364706816aba3e25717850c26c9cd0d89d"),
        (
            Algorithm::Sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            Algorithm::Sha384,
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed\
8086072ba1e7cc2358baeca134c825a7",
        ),
        (
            Algorithm::Sha512,
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
        ),
        (Algorithm::Crc32, "352441c2"),
    ];
    for (algorithm, expected) in cases {
        assert_eq!(hash(b"abc", algorithm), expected, "{algorithm:?}");
    }
}

#[test]
fn empty_and_multi_chunk_input() {
    assert_eq!(
        hash(b"", Algorithm::Md5),
        "d41d8cd98f00b204e9800998ecf8427e"
    );
    let data: Vec<u8> = (0..(CHUNK * 2 + 17)).map(|i| (i % 251) as u8).collect();
    use sha2::Digest as _;
    assert_eq!(
        hash(&data, Algorithm::Sha256),
        hex(&sha2::Sha256::digest(&data))
    );
}

#[test]
fn cancelled_returns_none_and_progress_is_reported() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("file.bin");
    std::fs::write(&file, b"abc").expect("write");
    assert!(
        compute(&file, Algorithm::Sha256, &AtomicBool::new(true), |_| {})
            .expect("hash")
            .is_none()
    );
    let mut reported = 0;
    let value = compute(&file, Algorithm::Crc32, &AtomicBool::new(false), |done| {
        reported = done
    })
    .expect("hash")
    .expect("not cancelled");
    assert_eq!(reported, 3);
    assert_eq!(value, "352441c2");
}
