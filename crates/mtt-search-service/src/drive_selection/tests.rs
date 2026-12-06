use super::*;

fn loaded() -> (tempfile::TempDir, DriveSelection) {
    let dir = tempfile::tempdir().unwrap();
    let selection = DriveSelection::default();
    selection.load(dir.path());
    (dir, selection)
}

#[test]
fn drives_to_index_are_unknown_until_the_first_discovery() {
    let (_dir, selection) = loaded();
    assert_eq!(selection.state().to_index, None);
    selection.record_discovered(&[]);
    assert_eq!(selection.state().to_index, Some(0));
    selection.record_discovered(&['C', 'D']);
    assert_eq!(selection.state().to_index, Some(drive_mask(&['C', 'D'])));
}

#[test]
fn missing_file_indexes_every_drive() {
    let (_dir, selection) = loaded();
    assert!(!selection.is_disabled('C'));
    assert!(selection.selection().all_enabled());
    assert!(selection.take_purgeable(|_| false).is_empty());
}

#[test]
fn set_persists_and_reloads_default_and_exceptions() {
    let (dir, selection) = loaded();
    let wanted = IndexingDriveSelection::all(false).with_drive('c', true);
    selection.set(wanted).unwrap();
    assert!(!selection.is_disabled('C'));
    assert!(selection.is_disabled('N'));

    let reloaded = DriveSelection::default();
    reloaded.load(dir.path());
    assert_eq!(reloaded.selection(), wanted);
    // Indexes of drives disabled before a restart are purged too.
    assert!(reloaded.take_purgeable(|_| false).contains(&'D'));
}

#[test]
fn a_file_of_letters_lists_drives_turned_off() {
    assert_eq!(
        parse("DE"),
        IndexingDriveSelection::all(true)
            .with_drive('D', false)
            .with_drive('E', false)
    );
    assert_eq!(
        parse("default=off\nexceptions=\n"),
        IndexingDriveSelection::all(false)
    );
}

#[test]
fn purge_waits_for_busy_indexers_and_skips_reenabled_drives() {
    let (_dir, selection) = loaded();
    let two_off = IndexingDriveSelection::all(true)
        .with_drive('D', false)
        .with_drive('E', false);
    selection.set(two_off).unwrap();

    assert_eq!(selection.take_purgeable(|letter| letter == 'D'), vec!['E']);
    assert!(selection.take_purgeable(|_| false).contains(&'D'));
    assert!(selection.take_purgeable(|_| false).is_empty());

    selection
        .set(IndexingDriveSelection::all(true).with_drive('F', false))
        .unwrap();
    selection.set(IndexingDriveSelection::all(true)).unwrap();
    assert!(selection.take_purgeable(|_| false).is_empty());
    assert!(!selection.is_disabled('F'));
}
