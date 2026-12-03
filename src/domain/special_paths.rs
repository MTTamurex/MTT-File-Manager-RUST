/// Internal identifiers for virtual (non-filesystem) views.
///
/// These constants are used for internal routing, navigation history,
/// and state comparison. They are NOT displayed to the user — display
/// text comes from the i18n system via `t!()` calls.
pub const COMPUTER_VIEW_ID: &str = "::computer::";
pub const RECYCLE_BIN_VIEW_ID: &str = "::recycle_bin::";
pub const TAG_VIEW_PREFIX: &str = "::tag::";
pub const SEARCH_VIEW_PREFIX: &str = "::search::";

pub fn tag_view_path(tag_id: i64) -> String {
    format!("{TAG_VIEW_PREFIX}{tag_id}")
}

pub fn tag_id_from_view_path(path: &str) -> Option<i64> {
    path.strip_prefix(TAG_VIEW_PREFIX)?.parse().ok()
}

pub fn is_tag_view_path(path: &str) -> bool {
    tag_id_from_view_path(path).is_some()
}

/// Separates the search id from the searched folder; `|` cannot occur in
/// Windows paths.
const SEARCH_VIEW_BASE_SEPARATOR: char = '|';

/// Results of a search in `base` and its subfolders. The id names a search
/// kept by the app; `base` survives restarts and history, where the search
/// itself may be gone, so the view can fall back to the folder.
pub fn search_view_path(search_id: u64, base: &str) -> String {
    format!("{SEARCH_VIEW_PREFIX}{search_id}{SEARCH_VIEW_BASE_SEPARATOR}{base}")
}

fn search_view_parts(path: &str) -> Option<(u64, &str)> {
    let (id, base) = path
        .strip_prefix(SEARCH_VIEW_PREFIX)?
        .split_once(SEARCH_VIEW_BASE_SEPARATOR)?;
    if base.is_empty() {
        return None;
    }
    Some((id.parse().ok()?, base))
}

pub fn search_id_from_view_path(path: &str) -> Option<u64> {
    search_view_parts(path).map(|(id, _)| id)
}

/// The folder a search view searched.
pub fn search_base_from_view_path(path: &str) -> Option<&str> {
    search_view_parts(path).map(|(_, base)| base)
}

pub fn is_search_view_path(path: &str) -> bool {
    search_id_from_view_path(path).is_some()
}

/// Returns `true` if the given path is a virtual view (not a real filesystem path).
pub fn is_virtual_path(path: &str) -> bool {
    path == COMPUTER_VIEW_ID
        || path == RECYCLE_BIN_VIEW_ID
        || is_tag_view_path(path)
        || is_search_view_path(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_view_paths_carry_the_id_and_the_searched_folder() {
        let path = search_view_path(7, r"C:\Users\user\Documents");
        assert!(is_virtual_path(&path));
        assert_eq!(search_id_from_view_path(&path), Some(7));
        assert_eq!(
            search_base_from_view_path(&path),
            Some(r"C:\Users\user\Documents")
        );
        assert_eq!(search_id_from_view_path("::search::7"), None);
        assert_eq!(search_id_from_view_path(r"::search::x|C:\"), None);
        assert_eq!(search_id_from_view_path("::search::7|"), None);
        assert!(!is_search_view_path(r"C:\Users"));
    }
}
