//! The non-name conditions of a search ([`SearchFilter`]), checked on index
//! records before their paths are resolved.

use std::collections::HashSet;
use std::path::Path;

use mtt_search_protocol::SearchFilter;

use super::SubtreeScope;

#[derive(Default)]
pub(crate) struct RecordFilter {
    is_dir: Option<bool>,
    extensions: HashSet<String>,
    drive: Option<char>,
    min_size: Option<u64>,
    max_size: Option<u64>,
    subtree: Option<SubtreeScope>,
}

impl RecordFilter {
    pub(crate) fn new(filter: &SearchFilter) -> Self {
        Self {
            is_dir: filter.is_dir,
            extensions: filter
                .extensions
                .iter()
                .map(|extension| extension.to_ascii_lowercase())
                .collect(),
            drive: filter.drive.map(|drive| drive.to_ascii_uppercase()),
            min_size: filter.min_size,
            max_size: filter.max_size,
            subtree: None,
        }
    }

    /// Limits matches to `scope`'s folder and the volume it is on.
    pub(crate) fn within(mut self, scope: SubtreeScope) -> Self {
        self.subtree = Some(scope);
        self
    }

    pub(crate) fn subtree(&self) -> Option<&SubtreeScope> {
        self.subtree.as_ref()
    }

    pub(crate) fn skips_volume(&self, drive: char) -> bool {
        let drive = drive.to_ascii_uppercase();
        self.drive.is_some_and(|wanted| wanted != drive)
            || self.subtree.is_some_and(|scope| scope.drive != drive)
    }

    /// Size bounds only apply once the volume's sizes are loaded: before
    /// that every size reads 0, and the app applies the bounds itself.
    pub(crate) fn accepts(&self, name: &str, is_dir: bool, size: u64, sizes_known: bool) -> bool {
        if self.is_dir.is_some_and(|wanted| wanted != is_dir) {
            return false;
        }
        if !self.extensions.is_empty() {
            // The same extension rule the app uses on full paths.
            let Some(extension) = Path::new(name).extension().and_then(|ext| ext.to_str()) else {
                return false;
            };
            if !self.extensions.contains(&extension.to_ascii_lowercase()) {
                return false;
            }
        }
        if is_dir || !sizes_known {
            return true;
        }
        self.min_size.is_none_or(|min| size >= min) && self.max_size.is_none_or(|max| size <= max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(filter: SearchFilter) -> RecordFilter {
        RecordFilter::new(&filter)
    }

    #[test]
    fn extensions_match_case_insensitively_on_the_last_extension() {
        let videos = filter(SearchFilter {
            extensions: vec!["mp4".into(), "MKV".into()],
            ..Default::default()
        });
        assert!(videos.accepts("clip.MP4", false, 0, true));
        assert!(videos.accepts("archive.tar.mkv", false, 0, true));
        assert!(!videos.accepts("clip.mp4.part", false, 0, true));
        assert!(!videos.accepts("mp4", false, 0, true));
    }

    #[test]
    fn size_bounds_skip_folders_and_unloaded_sizes() {
        let large = filter(SearchFilter {
            min_size: Some(100),
            ..Default::default()
        });
        assert!(!large.accepts("small.bin", false, 10, true));
        assert!(large.accepts("small.bin", false, 10, false));
        assert!(large.accepts("Folder", true, 0, true));
    }

    #[test]
    fn kind_and_drive_restrict_records_and_volumes() {
        let folders_on_d = filter(SearchFilter {
            is_dir: Some(true),
            drive: Some('d'),
            ..Default::default()
        });
        assert!(folders_on_d.accepts("Folder", true, 0, true));
        assert!(!folders_on_d.accepts("file.txt", false, 0, true));
        assert!(folders_on_d.skips_volume('C'));
        assert!(!folders_on_d.skips_volume('D'));
    }
}
