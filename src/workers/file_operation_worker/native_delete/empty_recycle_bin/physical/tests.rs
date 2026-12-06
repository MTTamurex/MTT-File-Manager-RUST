use super::*;

const ACCOUNT: &str = "S-1-5-21-0-0-0-1001";

fn entry(name: &str) -> PathBuf {
    PathBuf::from(format!(r"C:\$Recycle.Bin\{ACCOUNT}\{name}"))
}

fn present(_: &Path) -> EntryFiles {
    EntryFiles {
        data: true,
        index: true,
    }
}

fn select_names(paths: &[PathBuf], probe: impl Fn(&Path) -> EntryFiles) -> Selection<PathBuf> {
    select(paths, ACCOUNT, probe, |path| Ok(path.to_path_buf())).unwrap()
}

#[test]
fn entries_of_the_account_are_selected_once_in_request_order() {
    let first = entry("$RABC123.txt");
    let second = entry("$RFOLDER");
    let verbatim = PathBuf::from(format!(r"\\?\{}", first.display()));
    let bin_case = PathBuf::from(r"c:\$RECYCLE.BIN")
        .join(ACCOUNT)
        .join("$RABC123.txt");
    assert_eq!(
        select_names(
            &[
                second.clone(),
                first.clone(),
                verbatim,
                bin_case,
                first.clone()
            ],
            present
        ),
        Selection::Items(vec![second, first]),
    );
}

#[test]
fn verbatim_requests_are_parsed_as_drive_paths() {
    let data = entry("$RABC123.txt");
    let verbatim = PathBuf::from(format!(r"\\?\{}", data.display()));
    assert_eq!(
        select_names(&[verbatim], present),
        Selection::Items(vec![data])
    );
}

#[test]
fn other_shapes_and_accounts_use_the_enumeration() {
    for other in [
        PathBuf::from(r"C:\$Recycle.Bin\S-1-5-21-0-0-0-1002\$RABC123.txt"),
        entry("$IABC123.txt"),
        entry("file.txt"),
        PathBuf::from(r"::{645FF040-5081-101B-9F08-00AA002F954E}\entry"),
        PathBuf::from(r"C:\folder\$RABC123.txt"),
    ] {
        assert_eq!(
            select_names(&[entry("$RABC123.txt"), other.clone()], present),
            Selection::NotPhysical,
            "{}",
            other.display()
        );
    }
    assert_eq!(select_names(&[], present), Selection::NotPhysical);
}

#[test]
fn an_entry_missing_either_file_blocks_the_whole_selection() {
    let listed = entry("$RLISTED.txt");
    for (data, index) in [(false, true), (true, false), (false, false)] {
        let missing = entry("$RMISSING.txt");
        let probe = |path: &Path| {
            if path == missing {
                EntryFiles { data, index }
            } else {
                present(path)
            }
        };
        assert_eq!(
            select_names(&[listed.clone(), missing.clone()], probe),
            Selection::Blocked
        );
    }
}

#[test]
fn nothing_is_created_for_a_blocked_selection_and_creation_errors_propagate() {
    let data = entry("$RABC123.txt");
    let blocked = select(
        std::slice::from_ref(&data),
        ACCOUNT,
        |_| EntryFiles {
            data: false,
            index: true,
        },
        |_| -> windows::core::Result<()> { panic!("created an item for a blocked selection") },
    );
    assert_eq!(blocked.unwrap(), Selection::Blocked);
    let failed = select(std::slice::from_ref(&data), ACCOUNT, present, |_| {
        Err::<(), _>(windows::Win32::Foundation::E_ACCESSDENIED.into())
    });
    assert!(failed.is_err());
}

#[test]
fn entry_files_report_data_and_regular_index_files() {
    let directory = tempfile::tempdir().unwrap();
    let data = directory.path().join("$RENTRY.txt");
    let index = directory.path().join("$IENTRY.txt");
    assert!(matches!(
        entry_files(&data),
        EntryFiles {
            data: false,
            index: false
        }
    ));
    std::fs::create_dir(&data).unwrap();
    std::fs::create_dir(&index).unwrap();
    // A directory in place of the index file is not an index record.
    assert!(matches!(
        entry_files(&data),
        EntryFiles {
            data: true,
            index: false
        }
    ));
    std::fs::remove_dir(&index).unwrap();
    std::fs::write(&index, b"index").unwrap();
    assert!(matches!(
        entry_files(&data),
        EntryFiles {
            data: true,
            index: true
        }
    ));
}
