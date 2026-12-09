//! Folder sizes for the bin's capacity check when the index cannot answer.
use super::*;

thread_local! {
    /// Makes the index stand-in fail, as a stopped search service does.
    pub(super) static INDEX_DOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Stand-in for the MFT index, which serves only the installed app.
pub(super) fn indexed_folder_size(path: &Path) -> Option<u64> {
    if INDEX_DOWN.get() {
        return None;
    }
    walk(path)
}

fn walk(path: &Path) -> Option<u64> {
    let mut total = 0;
    for entry in std::fs::read_dir(path).ok()? {
        let entry = entry.ok()?;
        let metadata = entry.metadata().ok()?;
        total += if metadata.is_dir() {
            walk(&entry.path())?
        } else {
            metadata.len()
        };
    }
    Some(total)
}

fn tree() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    for part in 0..4 {
        let folder = root.path().join(format!("part-{part}")).join("deeper");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("file.bin"), vec![1u8; 100 + part]).unwrap();
    }
    std::fs::write(root.path().join("top.bin"), [1u8; 7]).unwrap();
    root
}

#[test]
fn a_stopped_index_falls_back_to_walking_the_folder() {
    let root = tree();
    let expected = 7 + 100 + 101 + 102 + 103;
    let recycler = DirectRecycler::new();
    INDEX_DOWN.set(true);
    let first = recycler.folder_size(root.path(), &|| false);
    let second = recycler.folder_size(root.path(), &|| false);
    INDEX_DOWN.set(false);
    assert_eq!(first, Some(expected));
    assert_eq!(second, Some(expected));
    // One failure is enough: later folders do not wait for the index again.
    assert!(recycler.index_failed.load(Ordering::Relaxed));
}

#[test]
fn the_walk_does_not_follow_junctions() {
    let root = tree();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("big.bin"), vec![0u8; 50_000]).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(root.path().join("link"))
        .arg(outside.path())
        .output()
        .unwrap();
    assert!(made.status.success());
    assert_eq!(
        walked_folder_size(root.path(), &|| false),
        Some(7 + 100 + 101 + 102 + 103)
    );
}

#[test]
fn a_cancelled_walk_gives_no_size() {
    let root = tree();
    assert_eq!(walked_folder_size(root.path(), &|| true), None);
}
