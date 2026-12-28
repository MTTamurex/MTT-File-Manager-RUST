use super::{apply, hidden_in, listing, skipped, HiddenEntry, Skip, E_ACCESSDENIED};
use crate::infrastructure::windows::shell_operations::delete_checked_entry;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use windows::Win32::Storage::FileSystem::{DELETE, FILE_SHARE_DELETE, FILE_SHARE_READ};

// Simulate an earlier deletion on a volume without POSIX unlink, regardless
// of what the volume hosting this test supports.
fn delete_on_last_close(item: &HiddenEntry) -> windows::core::Result<()> {
    let file = File::options().access_mode(DELETE.0).open(&item.data)?;
    delete_checked_entry(&file, false)?;
    Ok(())
}

#[test]
fn an_open_file_can_block_deletion_or_leave_it_pending_until_close() {
    let directory = tempfile::tempdir().unwrap();
    let entry = hidden_in(directory.path(), "OPEN.tmp", true);
    let entries = std::slice::from_ref(&entry);
    let shell = listing(&[], true);
    let mut reader = File::options();
    reader.read(true);

    let held = reader
        .share_mode(FILE_SHARE_READ.0)
        .open(&entry.data)
        .unwrap();
    let blocked = apply(entries, &shell, &|| false, delete_on_last_close);
    assert_eq!(blocked.pending_deletion, 0);
    assert_eq!(blocked.skipped[0].reason, Skip::Failed);
    drop(held);

    let held = reader
        .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .open(&entry.data)
        .unwrap();
    let pending = apply(entries, &shell, &|| false, delete_on_last_close);
    assert_eq!((pending.completed, pending.pending_deletion), (0, 1));
    assert_eq!(pending.skipped[0].reason, Skip::DeletePending);
    assert!(entry.index.unwrap().exists());
    drop(held);
    assert!(!entry.data.try_exists().unwrap());
}

#[test]
fn repair_skips_pending_data_without_an_index_and_reports_other_failures_separately() {
    let directory = tempfile::tempdir().unwrap();
    let entry = hidden_in(directory.path(), "PENDING.tmp", false);
    let _reader = File::open(&entry.data).unwrap();
    delete_on_last_close(&entry).unwrap();

    let denied = hidden_in(directory.path(), "DENIED.tmp", false);
    let report = apply(&[entry, denied], &listing(&[], true), &|| false, |item| {
        assert_eq!(item.name, "DENIED.tmp", "do not retry a pending deletion");
        Err(E_ACCESSDENIED.into())
    });
    assert_eq!((report.completed, report.pending_deletion), (0, 1));
    assert_eq!(
        skipped(&report),
        [
            ("PENDING.tmp".into(), Skip::DeletePending),
            ("DENIED.tmp".into(), Skip::Failed),
        ]
    );
}
