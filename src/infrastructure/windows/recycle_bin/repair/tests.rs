use super::actions::{apply, remove_orphan_records};
use super::scan::{classify, Listed};
use super::*;
use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::{E_ABORT, E_ACCESSDENIED};

mod pending_deletion;

const BIN: &str = r"C:\$Recycle.Bin\account";

fn listed(name: &str, is_dir: bool, age: Duration, now: SystemTime) -> Listed {
    Listed {
        path: Path::new(BIN).join(name),
        is_dir,
        is_reparse: false,
        len: 7,
        modified: now.checked_sub(age),
    }
}

fn listing(names: &[&Path], complete: bool) -> Listing {
    Listing {
        names: names.iter().map(|name| key(name)).collect(),
        complete,
    }
}

fn skipped(report: &ActionReport) -> Vec<(String, Skip)> {
    report
        .skipped
        .iter()
        .map(|skipped| {
            assert!(skipped.data.ends_with(format!("$R{}", skipped.name)));
            (skipped.name.clone(), skipped.reason)
        })
        .collect()
}

fn names(paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn records_without_data_are_orphans_only_once_old_enough() {
    let now = SystemTime::now();
    let old = MIN_RECORD_AGE + Duration::from_secs(1);
    let found = vec![
        listed("$IORPHAN.txt", false, old, now),
        listed("$IYOUNG.txt", false, Duration::from_secs(5), now),
        listed("$IPAIRED.txt", false, old, now),
        listed("$RPAIRED.txt", false, old, now),
        listed("$IFOLDER", true, old, now),
        listed("desktop.ini", false, old, now),
    ];
    let shell = listing(&[&Path::new(BIN).join("$RPAIRED.txt")], true);
    let classified = classify(found, &shell, now);
    assert_eq!(names(&classified.orphan_records), ["$IORPHAN.txt"]);
    assert!(classified.hidden.is_empty());
}

#[test]
fn data_not_listed_by_shell_is_hidden_with_its_unaccepted_record() {
    let now = SystemTime::now();
    let age = Duration::from_secs(3600);
    let found = vec![
        listed("$RLISTED.txt", false, age, now),
        listed("$ILISTED.txt", false, age, now),
        listed("$RNOINDEX.txt", false, age, now),
        listed("$RBADINDEX", true, age, now),
        listed("$IBADINDEX", false, age, now),
        // Being recycled while the bin was read: its record came afterwards.
        listed("$RRECYCLING.txt", false, age, now),
    ];
    // Shell compares case-insensitively and may report verbatim paths.
    let shell = listing(
        &[
            Path::new(r"\\?\c:\$RECYCLE.BIN\ACCOUNT\$RLISTED.TXT"),
            &Path::new(BIN).join("$RRECYCLING.txt"),
        ],
        true,
    );
    let classified = classify(found, &shell, now);
    let hidden: Vec<_> = classified
        .hidden
        .iter()
        .map(|(entry, index)| {
            (
                entry
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                index
                    .as_ref()
                    .map(|index| names(std::slice::from_ref(index))[0].clone()),
            )
        })
        .collect();
    assert_eq!(
        hidden,
        [
            ("$RNOINDEX.txt".to_string(), None),
            ("$RBADINDEX".to_string(), Some("$IBADINDEX".to_string())),
        ]
    );
    assert!(classified.orphan_records.is_empty());
}

#[test]
fn an_incomplete_listing_only_hides_data_without_a_record() {
    let now = SystemTime::now();
    let age = Duration::from_secs(3600);
    let found = vec![
        listed("$RNOINDEX.txt", false, age, now),
        listed("$RWITHINDEX.txt", false, age, now),
        listed("$IWITHINDEX.txt", false, age, now),
    ];
    // Shell named some item another way: a recorded entry may still be listed.
    let classified = classify(found, &listing(&[], false), now);
    let hidden: Vec<_> = classified
        .hidden
        .iter()
        .map(|(entry, _)| entry.path.clone())
        .collect();
    assert_eq!(names(&hidden), ["$RNOINDEX.txt"]);
}

fn hidden_in(directory: &Path, name: &str, with_index: bool) -> HiddenEntry {
    let data = directory.join(format!("$R{name}"));
    std::fs::write(&data, b"data").unwrap();
    let index = with_index.then(|| {
        let index = directory.join(format!("$I{name}"));
        std::fs::write(&index, b"index").unwrap();
        index
    });
    HiddenEntry {
        data,
        index,
        name: name.to_string(),
        is_dir: false,
        size: 4,
        modified_unix: 0,
    }
}

#[test]
fn actions_apply_only_to_entries_still_hidden() {
    let directory = tempfile::tempdir().unwrap();
    let done = hidden_in(directory.path(), "DONE.txt", true);
    let listed_again = hidden_in(directory.path(), "LISTED.txt", true);
    let record_appeared = hidden_in(directory.path(), "RECORD.txt", false);
    std::fs::write(directory.path().join("$IRECORD.txt"), b"index").unwrap();
    let mut vanished = hidden_in(directory.path(), "VANISHED.txt", false);
    std::fs::remove_file(&vanished.data).unwrap();
    vanished.index = None;
    let kept = hidden_in(directory.path(), "KEPT.txt", false);
    let failed = hidden_in(directory.path(), "FAILED.txt", true);
    let shell = listing(&[&listed_again.data], true);
    let entries = [
        done.clone(),
        listed_again.clone(),
        record_appeared.clone(),
        vanished,
        kept,
        failed.clone(),
    ];

    let mut touched = Vec::new();
    let report = apply(&entries, &shell, &|| false, |entry| {
        touched.push(entry.name.clone());
        match entry.name.as_str() {
            // Removed after an elevation prompt, yet reported as denied.
            "DONE.txt" => {
                std::fs::remove_file(&entry.data).unwrap();
                Err(E_ACCESSDENIED.into())
            }
            "FAILED.txt" => Err(E_ACCESSDENIED.into()),
            // Reported success while the data is still there.
            _ => Ok(()),
        }
    });
    assert_eq!(touched, ["DONE.txt", "KEPT.txt", "FAILED.txt"]);
    assert_eq!(report.completed, 1);
    assert_eq!(
        skipped(&report),
        [
            ("LISTED.txt".to_string(), Skip::NoLongerHidden),
            ("RECORD.txt".to_string(), Skip::NoLongerHidden),
            ("VANISHED.txt".to_string(), Skip::NoLongerHidden),
            ("KEPT.txt".to_string(), Skip::Failed),
            ("FAILED.txt".to_string(), Skip::Failed),
        ]
    );
    // Only the completed entry loses its unaccepted index record.
    assert!(!done.index.unwrap().exists());
    assert!(failed.index.unwrap().exists() && failed.data.exists());
    assert!(listed_again.data.exists() && record_appeared.data.exists());
}

#[test]
fn cancellation_leaves_the_remaining_entries_untouched() {
    let directory = tempfile::tempdir().unwrap();
    let entries = [
        hidden_in(directory.path(), "FIRST.txt", false),
        hidden_in(directory.path(), "SECOND.txt", false),
    ];
    let cancelled = std::cell::Cell::new(false);
    let report = apply(&entries, &listing(&[], true), &|| cancelled.get(), |_| {
        cancelled.set(true);
        Err(E_ABORT.into())
    });
    assert_eq!(report.completed, 0);
    assert_eq!(
        skipped(&report),
        [
            ("FIRST.txt".to_string(), Skip::Cancelled),
            ("SECOND.txt".to_string(), Skip::Cancelled),
        ]
    );
    assert!(entries.iter().all(|entry| entry.data.exists()));
}

#[test]
fn only_old_records_without_data_are_removed() {
    let directory = tempfile::tempdir().unwrap();
    let record = |name: &str, age: Duration| {
        let path = directory.path().join(name);
        let file = std::fs::File::create(&path).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
        path
    };
    let old = MIN_RECORD_AGE + Duration::from_secs(60);
    let orphan = record("$IORPHAN.txt", old);
    let young = record("$IYOUNG.txt", Duration::ZERO);
    let paired = record("$IPAIRED.txt", old);
    std::fs::write(directory.path().join("$RPAIRED.txt"), b"data").unwrap();
    let folder = directory.path().join("$IFOLDER");
    std::fs::create_dir(&folder).unwrap();

    let removed = remove_orphan_records(&[
        orphan.clone(),
        young.clone(),
        paired.clone(),
        folder.clone(),
    ]);
    assert_eq!(removed, 1);
    assert!(!orphan.exists());
    assert!(young.exists() && paired.exists() && folder.is_dir());
}

#[test]
fn recovery_never_targets_a_bin_directory() {
    let report = recover(&[], Path::new(r"D:\$RECYCLE.BIN\account"), &|| false);
    assert_eq!(report.unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
}

/// Removes synthetic bin entries, hidden or not, even after a failed check.
struct SyntheticEntries(Vec<PathBuf>);

impl Drop for SyntheticEntries {
    fn drop(&mut self) {
        for data in &self.0 {
            let _ = std::fs::remove_dir_all(data);
            let _ = std::fs::remove_file(data);
            if let Some(index) =
                crate::infrastructure::windows::recycle_bin::entries::index_file(data)
            {
                let _ = std::fs::remove_file(index);
            }
        }
    }
}

#[test]
#[ignore = "writes synthetic entries into the real Recycle Bin; run with --ignored"]
fn hidden_synthetic_entries_are_found_recovered_and_deleted() {
    use crate::infrastructure::delete_engine::recycle::direct::{Direct, DirectRecycler};
    use crate::infrastructure::windows::recycle_bin::{
        entries, enumerate_recycle_bin, ComApartmentGuard,
    };
    let _com = ComApartmentGuard::init_sta_best_effort();
    let source = tempfile::tempdir().unwrap();
    let canonical = std::fs::canonicalize(source.path()).unwrap();
    let text = canonical.to_string_lossy().into_owned();
    let root = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
    let names = ["synthetic-recover.txt", "synthetic-delete.txt"];
    let recycler = DirectRecycler::new();
    for name in names {
        let path = root.join(name);
        std::fs::write(&path, name).unwrap();
        if recycler.try_recycle(&path, &|| false) != Direct::Recycled {
            println!("[repair] direct recycling unavailable here; nothing to check");
            return;
        }
    }
    drop(recycler);
    let recycled: Vec<(PathBuf, PathBuf)> = enumerate_recycle_bin()
        .unwrap()
        .into_iter()
        .filter(|item| item.original_path.starts_with(&root))
        .map(|item| (item.original_path, item.physical_path))
        .collect();
    let _cleanup = SyntheticEntries(recycled.iter().map(|(_, data)| data.clone()).collect());
    assert_eq!(recycled.len(), names.len());
    // Hide both entries the way a lost index record would.
    for (_, data) in &recycled {
        std::fs::remove_file(entries::index_file(data).unwrap()).unwrap();
    }

    let account = crate::infrastructure::windows::folder_access::process_user_sid().unwrap();
    let found: Vec<Listed> =
        crate::infrastructure::windows::recycle_bin::bins::bin_directories(&account)
            .iter()
            .flat_map(|bin| super::scan::read_bin(bin).unwrap())
            .collect();
    let classified = classify(found, &shell_listed(&|| false).unwrap(), SystemTime::now());
    let hidden = |original: &str| {
        let (_, data) = recycled
            .iter()
            .find(|(path, _)| path.ends_with(original))
            .unwrap();
        let (entry, index) = classified
            .hidden
            .iter()
            .find(|(entry, _)| key(&entry.path) == key(data))
            .expect("hidden entry not reported");
        assert!(index.is_none());
        HiddenEntry {
            data: entry.path.clone(),
            index: None,
            name: entries::display_name(&entry.path).unwrap().to_string(),
            is_dir: false,
            size: entry.len,
            modified_unix: 0,
        }
    };
    let to_recover = hidden(names[0]);
    let to_delete = hidden(names[1]);

    let destination = tempfile::tempdir().unwrap();
    let report = recover(
        std::slice::from_ref(&to_recover),
        destination.path(),
        &|| false,
    )
    .unwrap();
    assert_eq!((report.completed, report.skipped.len()), (1, 0));
    assert!(!to_recover.data.exists());
    let recovered = destination.path().join(&to_recover.name);
    assert_eq!(std::fs::read_to_string(recovered).unwrap(), names[0]);

    let report = delete(std::slice::from_ref(&to_delete), &|| false).unwrap();
    assert_eq!((report.completed, report.skipped.len()), (1, 0));
    assert!(!to_delete.data.exists());
    println!("[repair] found, recovered and deleted synthetic hidden entries");
}
