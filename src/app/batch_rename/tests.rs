use super::*;
use destination_checks::{Outcome, Probe};
use std::fs::File;

#[test]
fn shortcut_conflicts_use_the_name_sent_to_the_worker() {
    use crate::domain::network_location::{NetworkLocation, NetworkLocationKind};
    let link = NetworkLocation {
        shortcut_path: "first.lnk".into(),
        path: "folder".into(),
        label: "first".into(),
        kind: NetworkLocationKind::LinkFile,
    };
    let mut state = BatchRenameState::new(vec!["first.lnk".into(), "second.lnk".into()]);
    state.edit_individually = true;
    state
        .individual_names
        .insert("first.lnk".into(), "project".into());
    state
        .individual_names
        .insert("second.lnk".into(), "project.lnk".into());
    let preview = state.build_preview(
        |_, name| link.rename_filename(&name),
        |_| Outcome::Value(false),
    );
    assert!(preview
        .iter()
        .all(|r| r.status == PreviewStatus::Duplicate && r.new_name == "project.lnk"));
}

#[test]
fn differently_cased_destinations_follow_the_directory_policy() {
    let dir = PathBuf::from("folder");
    let first = dir.join("first.txt");
    let second = dir.join("second.txt");
    let third = dir.join("third.txt");
    let mut state = BatchRenameState::new(vec![first.clone(), second.clone(), third.clone()]);
    state.edit_individually = true;
    state.individual_names.insert(first, "report.txt".into());
    state.individual_names.insert(second, "Report.txt".into());
    state.individual_names.insert(third, "Report.txt".into());

    let insensitive = state.build_preview(|_, name| name, |_| Outcome::Value(false));
    assert!(insensitive
        .iter()
        .all(|row| row.status == PreviewStatus::Duplicate));

    let sensitive = state.build_preview(
        |_, name| name,
        |probe| match probe {
            Probe::CaseSensitivity(parent) => {
                assert_eq!(parent, dir);
                Outcome::Value(true)
            }
            Probe::Source(..) | Probe::Destination(..) => Outcome::Value(false),
            Probe::DirectoryRoute(..) => {
                unreachable!("synchronous fixture does not route probes")
            }
        },
    );
    assert_eq!(sensitive[0].status, PreviewStatus::Ready);
    assert!(sensitive[1..]
        .iter()
        .all(|row| row.status == PreviewStatus::Duplicate));
    state.sources.pop();
    let sensitive = state.build_preview(
        |_, name| name,
        |probe| Outcome::Value(matches!(probe, Probe::CaseSensitivity(_))),
    );
    assert!(sensitive
        .iter()
        .all(|row| row.status == PreviewStatus::Ready));
}

#[test]
fn windows_name_comparison_keeps_kelvin_sign_distinct() {
    let first = PathBuf::from("first.txt");
    let second = PathBuf::from("second.txt");
    let mut state = BatchRenameState::new(vec![first.clone(), second.clone()]);
    state.edit_individually = true;
    state.individual_names.insert(first, "K.txt".into());
    state
        .individual_names
        .insert(second.clone(), "\u{212a}.txt".into());

    let preview = state.build_preview(|_, name| name, |_| Outcome::Value(false));
    assert!(preview.iter().all(|row| row.status == PreviewStatus::Ready));

    state.individual_names.insert(second, "k.txt".into());
    let preview = state.build_preview(|_, name| name, |_| Outcome::Value(false));
    assert!(preview
        .iter()
        .all(|row| row.status == PreviewStatus::Duplicate));
}

#[test]
fn individual_names_follow_sources_and_share_preview_validation() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    File::create(&first).unwrap();
    File::create(&second).unwrap();
    let mut state = BatchRenameState::new(vec![first.clone(), second.clone()]);
    state.edit_individually = true;
    state
        .individual_names
        .insert(first.clone(), "custom.txt".into());
    state.sources.swap(0, 1);
    state.name_template = "generated".into();
    let preview = state.compute_preview();
    assert_eq!(preview[0].new_name, "generated (1).txt");
    assert_eq!(preview[1].new_name, "custom.txt");
    state
        .individual_names
        .insert(second.clone(), "CUSTOM.txt".into());
    assert!(state
        .compute_preview()
        .iter()
        .all(|r| r.status == PreviewStatus::Duplicate));
    for invalid in ["", "../outside.txt", "NUL.txt"] {
        state
            .individual_names
            .insert(second.clone(), invalid.into());
        assert!(matches!(
            state.compute_preview()[0].status,
            PreviewStatus::Invalid(_)
        ));
    }
    state.edit_individually = false;
    assert_eq!(state.compute_preview()[1].new_name, "generated (2).txt");
}

#[test]
fn a_destination_freed_by_another_selected_file_is_ready() {
    let dir = tempfile::tempdir().unwrap();
    let source_one = dir.path().join("Photo1.txt");
    let source_two = dir.path().join("Photo2.txt");
    File::create(&source_one).unwrap();
    File::create(&source_two).unwrap();

    let mut state = BatchRenameState::new(vec![source_one, source_two]);
    state.name_template = "Photo".to_string();
    state.separator = NumberSeparator::None;
    state.start = 2;
    state.step = 1;

    // Photo2.txt moves to Photo3.txt first, freeing its name for Photo1.txt.
    let preview = state.compute_preview();

    assert_eq!(preview[0].status, PreviewStatus::Ready);
    assert_eq!(preview[1].status, PreviewStatus::Ready);
}

#[test]
fn shell_path_limit_does_not_reject_a_long_case_only_rename() {
    let folder = PathBuf::from(r"C:\")
        .join("a".repeat(140))
        .join("b".repeat(140));
    let source = folder.join("file.txt");
    let mut state = BatchRenameState::new(vec![source.clone()]);
    state.edit_individually = true;
    state
        .individual_names
        .insert(source.clone(), "other.txt".into());
    let preview = state.build_preview(|_, name| name, |_| panic!("unsupported path"));
    assert_eq!(preview[0].status, PreviewStatus::PathTooLong);
    state.individual_names.insert(source, "FILE.txt".into());
    let preview = state.build_preview(|_, name| name, |_| Outcome::Value(false));
    assert_eq!(preview[0].status, PreviewStatus::Ready);
}

#[test]
fn no_op_rename_is_skipped_without_a_destination_probe() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("Photo1.txt");
    File::create(&source).unwrap();

    let mut state = BatchRenameState::new(vec![source]);
    state.name_template = "Photo".to_string();
    state.separator = NumberSeparator::None;
    state.start = 1;

    let preview = state.build_preview(|_, name| name, |_| panic!("no destination to check"));

    assert_eq!(preview[0].status, PreviewStatus::NoChanges);
}

#[test]
fn duplicate_destinations_in_same_batch_are_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let source_one = dir.path().join("A.txt");
    let source_two = dir.path().join("B.txt");
    File::create(&source_one).unwrap();
    File::create(&source_two).unwrap();

    let mut state = BatchRenameState::new(vec![source_one, source_two]);
    state.name_template = "Photo".to_string();
    state.separator = NumberSeparator::None;
    state.start = 1;
    state.step = 0;

    let preview = state.compute_preview();

    assert!(preview
        .iter()
        .all(|row| row.status == PreviewStatus::Duplicate));
}
