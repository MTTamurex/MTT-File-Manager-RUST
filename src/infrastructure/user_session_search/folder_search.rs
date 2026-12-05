//! Name search limited to one folder of a session-indexed volume (the
//! toolbar search with "include subfolders" on).

use mtt_search_protocol::name_query::NameQuery;
use mtt_search_protocol::SearchResultItem;

use super::{visit_volume_query, UserSessionSearchIndex};

impl UserSessionSearchIndex {
    /// Matches of `query` inside `root` and its subfolders, or `None` when no
    /// session volume covers `root`'s drive. The flag reports results cut at
    /// `limit`.
    pub(crate) fn search_in_folder(
        &self,
        query: &str,
        root: &str,
        limit: usize,
        is_cancelled: impl Fn() -> bool,
    ) -> Option<(Vec<SearchResultItem>, bool)> {
        let drive = root.chars().next()?;
        if crate::infrastructure::indexing_drives::is_disabled(drive) {
            return None;
        }
        let volume = self
            .volumes
            .iter()
            .find(|(letter, _)| letter.eq_ignore_ascii_case(&drive))?
            .1;
        let prefix = folder_prefix(root);
        let matcher = NameQuery::new(query);
        let mut results = Vec::new();
        let mut truncated = false;
        if !matcher.is_empty() {
            visit_volume_query(volume, &matcher, &is_cancelled, |item| {
                if !is_below(&item.full_path, &prefix) {
                    return true;
                }
                if results.len() >= limit {
                    truncated = true;
                    return false;
                }
                results.push(SearchResultItem {
                    name: item.name.to_string(),
                    full_path: item.full_path.to_string(),
                    is_dir: item.is_dir,
                    size: item.size,
                });
                true
            });
        }
        Some((results, truncated))
    }
}

/// `root` lowercased with one trailing separator.
fn folder_prefix(root: &str) -> String {
    let mut prefix = root.trim_end_matches('\\').to_lowercase();
    prefix.push('\\');
    prefix
}

fn is_below(path: &str, prefix: &str) -> bool {
    path.len() > prefix.len()
        && path.is_char_boundary(prefix.len())
        && path[..prefix.len()].to_lowercase() == prefix
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_items_below_the_folder_match() {
        let prefix = folder_prefix(r"X:\Vault\Docs");
        assert!(is_below(r"X:\Vault\Docs\a.txt", &prefix));
        assert!(is_below(r"x:\vault\docs\Sub\b.txt", &prefix));
        assert!(!is_below(r"X:\Vault\Docs", &prefix));
        assert!(!is_below(r"X:\Vault\Docs2\c.txt", &prefix));
        assert!(!is_below(r"X:\Other\a.txt", &prefix));
    }

    #[test]
    fn a_drive_root_covers_the_whole_drive() {
        let prefix = folder_prefix(r"X:\");
        assert_eq!(prefix, r"x:\");
        assert!(is_below(r"X:\a.txt", &prefix));
    }
}
