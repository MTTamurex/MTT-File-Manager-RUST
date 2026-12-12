use super::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn preview_cache_is_reused_until_progress_or_a_deadline() {
    let mut state = BatchRenameState::new(vec!["sample.txt".into()]);
    state.name_template.clear(); // No filesystem work for this fixture.
    let (first, _) = state.live_preview(|_, name| name);
    let cache = state.cached_preview.as_mut().unwrap();
    cache.1.refreshing = true;
    cache.1.recheck_at = Some(Instant::now() + Duration::from_secs(5));
    let (cached, _) =
        state.live_preview(|_, _| panic!("unchanged pending work rebuilt the preview"));
    assert!(Arc::ptr_eq(&first, &cached));

    // A different worker revision invalidates the snapshot immediately.
    state.cached_preview.as_mut().unwrap().2 = usize::MAX;
    let (updated, _) = state.live_preview(|_, name| name);
    assert!(!Arc::ptr_eq(&first, &updated));

    state.cached_preview.as_mut().unwrap().1.recheck_at = Some(Instant::now());
    let (after_deadline, _) = state.live_preview(|_, name| name);
    assert!(!Arc::ptr_eq(&updated, &after_deadline));
}

#[test]
fn unstarted_and_timed_out_checks_have_distinct_preview_states() {
    let state = BatchRenameState::new(vec!["first.txt".into(), "second.txt".into()]);
    let rows = state.build_preview(
        |_, name| name,
        |probe| match probe {
            Probe::Source(_) => Outcome::Value(false),
            Probe::Destination(source, _) if source == Path::new("first.txt") => {
                Outcome::CannotStart
            }
            Probe::Destination(..) => Outcome::TimedOut,
            Probe::CaseSensitivity(_) | Probe::DirectoryRoute(_) => {
                panic!("destinations are distinct")
            }
        },
    );
    assert_eq!(rows[0].status, PreviewStatus::CheckNotStarted);
    assert_eq!(rows[1].status, PreviewStatus::TimedOut);
}

#[test]
fn unavailable_source_is_not_ready_even_when_the_destination_is_free() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("file.txt");
    std::fs::File::create(&source).unwrap();
    let state = BatchRenameState::new(vec![source.clone()]);
    assert_eq!(state.compute_preview()[0].status, PreviewStatus::Ready);

    std::fs::rename(&source, dir.path().join("moved.txt")).unwrap();
    assert_eq!(
        state.compute_preview()[0].status,
        PreviewStatus::SourceUnavailable
    );
}

#[test]
fn unavailable_origin_releases_its_duplicate_destination() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    std::fs::File::create(&first).unwrap();
    std::fs::File::create(&second).unwrap();
    let mut state = BatchRenameState::new(vec![first.clone(), second.clone()]);
    state.edit_individually = true;
    for source in [&first, &second] {
        state
            .individual_names
            .insert(source.clone(), "new.txt".into());
    }
    assert!(state
        .compute_preview()
        .iter()
        .all(|row| row.status == PreviewStatus::Duplicate));
    let pending = state.build_preview(
        |_, name| name,
        |probe| match probe {
            Probe::Source(path) => {
                if path == first {
                    Outcome::Pending
                } else {
                    Outcome::Value(false)
                }
            }
            _ => panic!("the shared destination must wait for both origins"),
        },
    );
    assert!(pending
        .iter()
        .all(|row| row.status == PreviewStatus::Checking));

    std::fs::rename(first, dir.path().join("moved.txt")).unwrap();
    let rows = state.compute_preview();
    assert_eq!(rows[0].status, PreviewStatus::SourceUnavailable);
    assert_eq!(rows[1].status, PreviewStatus::Ready);
}

fn files(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            std::fs::File::create(&path).unwrap();
            path
        })
        .collect()
}

fn rename_to(state: &mut BatchRenameState, renames: &[(&PathBuf, &str)]) {
    state.edit_individually = true;
    for (source, name) in renames {
        state
            .individual_names
            .insert((*source).clone(), (*name).into());
    }
}

#[test]
fn swapping_names_inside_the_batch_is_ready() {
    let dir = tempfile::tempdir().unwrap();
    let paths = files(dir.path(), &["first.txt", "second.txt"]);
    let mut state = BatchRenameState::new(paths.clone());
    rename_to(
        &mut state,
        &[(&paths[0], "second.txt"), (&paths[1], "first.txt")],
    );
    assert!(state
        .compute_preview()
        .iter()
        .all(|row| row.status == PreviewStatus::Ready));
}

#[test]
fn a_swap_needs_room_for_its_temporary_name() {
    // 239 characters: the files fit under MAX_PATH, the temporary name does not.
    let folder = PathBuf::from(r"C:\")
        .join("a".repeat(120))
        .join("b".repeat(115));
    let paths = [folder.join("x.txt"), folder.join("y.txt")];
    let mut state = BatchRenameState::new(paths.to_vec());
    rename_to(&mut state, &[(&paths[0], "y.txt"), (&paths[1], "x.txt")]);
    let rows = state.build_preview(
        |_, name| name,
        |probe| match probe {
            Probe::Source(_) => Outcome::Value(false),
            _ => panic!("a swap needs no destination probe"),
        },
    );
    assert!(rows
        .iter()
        .all(|row| row.status == PreviewStatus::PathTooLong));
}

#[test]
fn a_chain_is_ready_only_while_its_last_destination_is_free() {
    let dir = tempfile::tempdir().unwrap();
    let paths = files(dir.path(), &["first.txt", "second.txt"]);
    let mut state = BatchRenameState::new(paths.clone());
    rename_to(
        &mut state,
        &[(&paths[0], "second.txt"), (&paths[1], "third.txt")],
    );
    assert!(state
        .compute_preview()
        .iter()
        .all(|row| row.status == PreviewStatus::Ready));

    // The end of the chain is occupied by a file outside the batch.
    files(dir.path(), &["third.txt"]);
    assert!(state
        .compute_preview()
        .iter()
        .all(|row| row.status == PreviewStatus::Unavailable));
}

#[test]
fn a_name_held_by_an_unchanged_row_stays_occupied() {
    let dir = tempfile::tempdir().unwrap();
    let paths = files(dir.path(), &["first.txt", "second.txt"]);
    let mut state = BatchRenameState::new(paths.clone());
    // The second row keeps its name, so it never moves out of the way.
    rename_to(
        &mut state,
        &[(&paths[0], "second.txt"), (&paths[1], "second.txt")],
    );
    let rows = state.compute_preview();
    assert_eq!(rows[0].status, PreviewStatus::Unavailable);
    assert_eq!(rows[1].status, PreviewStatus::NoChanges);
}

#[test]
fn confirmation_requires_review_if_an_eligible_origin_disappears() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    std::fs::File::create(&first).unwrap();
    std::fs::File::create(&second).unwrap();
    let mut state = BatchRenameState::new(vec![first.clone(), second]);
    let submitted = std::sync::Arc::new(state.compute_preview());
    assert!(submitted
        .iter()
        .all(|row| row.status == PreviewStatus::Ready));

    std::fs::rename(first, dir.path().join("moved.txt")).unwrap();
    state.request_apply(&submitted);
    let updated = std::sync::Arc::new(state.compute_preview());
    assert_eq!(updated[0].status, PreviewStatus::SourceUnavailable);
    assert_eq!(updated[1].status, PreviewStatus::Ready);
    assert!(!state.confirm_apply(&updated));

    state.request_apply(&updated);
    assert!(state.confirm_apply(&state.compute_preview()));
}
