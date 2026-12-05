use super::*;

#[test]
fn missing_file_indexes_every_drive() {
    let dir = tempfile::tempdir().unwrap();
    let selection = DriveSelection::default();
    selection.load(dir.path());
    assert!(!selection.is_disabled('C'));
    assert!(selection.disabled_letters().is_empty());
    assert!(selection.take_purgeable(|_| false).is_empty());
}

#[test]
fn set_persists_and_reloads_uppercase_letters() {
    let dir = tempfile::tempdir().unwrap();
    let selection = DriveSelection::default();
    selection.load(dir.path());
    selection.set(&['e', 'D']).unwrap();
    assert!(selection.is_disabled('d'));
    assert_eq!(selection.disabled_letters(), vec!['D', 'E']);

    let reloaded = DriveSelection::default();
    reloaded.load(dir.path());
    assert_eq!(reloaded.disabled_letters(), vec!['D', 'E']);
    // Indexes of drives disabled before a restart are purged too.
    assert_eq!(reloaded.take_purgeable(|_| false), vec!['D', 'E']);
}

#[test]
fn purge_waits_for_busy_indexers_and_skips_reenabled_drives() {
    let dir = tempfile::tempdir().unwrap();
    let selection = DriveSelection::default();
    selection.load(dir.path());
    selection.set(&['D', 'E']).unwrap();

    assert_eq!(selection.take_purgeable(|letter| letter == 'D'), vec!['E']);
    assert!(selection.take_purgeable(|_| false).contains(&'D'));
    assert!(selection.take_purgeable(|_| false).is_empty());

    selection.set(&['F']).unwrap();
    selection.set(&[]).unwrap();
    assert!(selection.take_purgeable(|_| false).is_empty());
    assert!(!selection.is_disabled('F'));
}
