//! Copies with byte-for-byte verification on: every file arrives intact.
#[test]
fn verified_copy_publishes_identical_files() {
    use std::sync::atomic::Ordering;
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let target = root.path().join("target");
    std::fs::create_dir_all(source.join("inner")).unwrap();
    std::fs::create_dir(&target).unwrap();
    let files = [
        ("empty.bin", Vec::new()),
        ("small.bin", (0..5000u32).map(|i| (i % 251) as u8).collect()),
        ("inner/large.bin", vec![7u8; 3 * 1024 * 1024 + 17]),
    ];
    for (name, data) in &files {
        std::fs::write(source.join(name), data).unwrap();
    }
    let progress = mtt_copy_engine::Progress::default();
    progress.verify.store(true, Ordering::Relaxed);
    let summary = mtt_copy_engine::copy(std::slice::from_ref(&source), &target, &progress).unwrap();
    assert_eq!(summary.failures, 0, "{:?}", summary.first_error);
    assert_eq!(summary.files_copied, files.len());
    // Every byte was read back, and that reading counted as work.
    let total = progress.total_bytes.load(Ordering::Relaxed);
    assert_eq!(progress.bytes_verified.load(Ordering::Relaxed), total);
    assert_eq!(progress.work(), (2 * total, 2 * total));
    assert!(!progress.verifying());
    for (name, data) in &files {
        assert_eq!(
            &std::fs::read(target.join("source").join(name)).unwrap(),
            data
        );
    }
}
