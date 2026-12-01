use std::time::{Duration, Instant};

use windows::Win32::Foundation::HANDLE;

use super::dir_auth_cache::DirAuthorizer;
use super::{current_client_can_read_path, ensure_client_connected, PipeImpersonationGuard};
use crate::file_index;
use crate::volume_indices::VolumeIndexHandle;
use mtt_search_protocol::search_pattern::SearchPattern;
use mtt_search_protocol::SearchFilter;

/// Shorter than the client-side pipe I/O timeout (8 s), like page requests.
const COUNT_DEADLINE: Duration = Duration::from_secs(5);
const CLIENT_CONNECTION_CHECK_INTERVAL: usize = 64;

/// Matches the client may see, counted in one pass: each match is checked
/// through its parent directory, like page results, so the count matches
/// the pages. Returns `(total, complete)`.
pub fn collect_authorized_match_count(
    pipe: HANDLE,
    handles: &[VolumeIndexHandle],
    query: SearchPattern<'_>,
    filter: &SearchFilter,
) -> Result<(u32, bool), String> {
    if query.is_empty() {
        return Ok((0, true));
    }
    let mut dirs = DirAuthorizer::for_pipe(pipe, handles);
    let _impersonation = PipeImpersonationGuard::new(pipe)?;
    let deadline = Instant::now() + COUNT_DEADLINE;
    count_with(
        handles,
        query,
        &file_index::RecordFilter::new(filter),
        deadline,
        || ensure_client_connected(pipe),
        |dir, security| dirs.is_allowed(dir, security, current_client_can_read_path),
    )
}

fn count_with<'a>(
    handles: &[VolumeIndexHandle],
    query: impl Into<SearchPattern<'a>>,
    filter: &file_index::RecordFilter,
    deadline: Instant,
    check_connection: impl Fn() -> Result<(), String>,
    mut dir_allowed: impl FnMut(&str, Option<file_index::DirSecurity>) -> bool,
) -> Result<(u32, bool), String> {
    let mut total = 0u32;
    let mut cut_short = false;
    let mut checked = 0usize;
    let scanned_all = file_index::visit_match_parents(
        handles,
        query,
        filter,
        deadline,
        &check_connection,
        |groups| {
            for group in groups {
                if checked.is_multiple_of(CLIENT_CONNECTION_CHECK_INTERVAL) {
                    check_connection()?;
                    if Instant::now() >= deadline {
                        cut_short = true;
                        return Ok(());
                    }
                }
                checked += 1;
                if dir_allowed(&group.path, group.security) {
                    if let Some(error) = group.match_error {
                        return Err(error.to_owned());
                    }
                    total = total.saturating_add(group.count);
                }
            }
            Ok(())
        },
    )?;
    Ok((total, scanned_all && !cut_short))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_index::{IndexState, VolumeIndex};
    use crate::volume_indices::handle_from;

    #[test]
    fn denied_directories_do_not_count_and_each_directory_is_checked_once() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        assert!(index.insert_record(20, "Data", 5, true, false));
        assert!(index.insert_record(21, "Restricted", 5, true, false));
        for frn in 30..40 {
            assert!(index.insert_record(frn, "file.txt", 20, false, false));
        }
        for frn in 40..45 {
            assert!(index.insert_record(frn, "file.txt", 21, false, false));
        }
        let mut checked = Vec::new();

        let count = count_with(
            &[handle_from(index)],
            "file",
            &file_index::RecordFilter::default(),
            Instant::now() + Duration::from_secs(5),
            || Ok(()),
            |dir, _| {
                checked.push(dir.to_owned());
                dir == r"C:\Data"
            },
        )
        .unwrap();

        checked.sort();
        assert_eq!(count, (10, true));
        assert_eq!(checked, [r"C:\Data", r"C:\Restricted"]);
    }

    #[test]
    fn a_disconnected_client_stops_the_count() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        assert!(index.insert_record(20, "file.txt", 5, false, false));

        let result = count_with(
            &[handle_from(index)],
            "file",
            &file_index::RecordFilter::default(),
            Instant::now() + Duration::from_secs(5),
            || Err("Client disconnected".to_owned()),
            |_, _| panic!("no access checks after a disconnect"),
        );

        assert_eq!(result, Err("Client disconnected".to_owned()));
    }

    #[test]
    fn a_regex_error_is_reported_only_for_an_authorized_parent() {
        use mtt_search_protocol::search_pattern::{SearchMode, REGEX_MATCH_FAILED};

        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        assert!(index.insert_record(20, "Data", 5, true, false));
        assert!(index.insert_record(21, "aa1", 20, false, false));
        assert!(index.insert_record(22, "Restricted", 5, true, false));
        let expensive_name = format!("{}x", "a".repeat(64));
        assert!(index.insert_record(23, &expensive_name, 22, false, false));

        let handles = [handle_from(index)];
        let pattern = SearchPattern {
            text: r"(*NO_AUTO_POSSESS)^(a+)+\d$",
            mode: SearchMode::Regex,
        };
        let scan = |allow_restricted| {
            count_with(
                &handles,
                pattern,
                &file_index::RecordFilter::default(),
                Instant::now() + Duration::from_secs(5),
                || Ok(()),
                |dir, _| allow_restricted || dir == r"C:\Data",
            )
        };
        assert_eq!(scan(false), Ok((1, true)));
        assert_eq!(scan(true), Err(REGEX_MATCH_FAILED.to_owned()));
    }
}
