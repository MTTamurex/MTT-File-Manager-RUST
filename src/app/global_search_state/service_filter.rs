//! The search filters the service applies before paging, so every page and
//! the total only hold matches of the chosen category, drive and size.
//! The MTT wire format does not include creation dates or tags.

use super::{DriveFilter, GlobalSearchCategory, GlobalSearchState};

pub(crate) const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "bmp", "webp", "tiff", "tif", "svg", "heic", "avif", "ico",
];
pub(crate) const AUDIO_EXTENSIONS: &[&str] =
    &["mp3", "wav", "flac", "aac", "ogg", "wma", "m4a", "opus"];
pub(crate) const APPLICATION_EXTENSIONS: &[&str] = &[
    "exe", "msi", "msix", "appx", "com", "scr", "lnk", "bat", "cmd", "ps1",
];
pub(crate) const DOCUMENT_EXTENSIONS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "rtf", "odt", "csv",
];

/// The service-side part of the filters chosen in the UI. Turned into a
/// protocol filter on the search worker: the video list reads the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceFilterSpec {
    pub category: GlobalSearchCategory,
    pub drives: DriveFilter,
    pub min_size_bytes: Option<u64>,
    pub max_size_bytes: Option<u64>,
    pub(crate) created: (Option<u64>, Option<u64>),
}

impl Default for ServiceFilterSpec {
    fn default() -> Self {
        Self {
            category: GlobalSearchCategory::All,
            drives: DriveFilter::default(),
            min_size_bytes: None,
            max_size_bytes: None,
            created: (None, None),
        }
    }
}

fn owned(extensions: &[&str]) -> Vec<String> {
    extensions
        .iter()
        .map(|extension| extension.to_string())
        .collect()
}

/// Resolved once on the worker. Only the MTT wire format needs to split
/// this into one request per selected drive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SearchFilter {
    pub is_dir: Option<bool>,
    pub extensions: Vec<String>,
    pub drives: DriveFilter,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
}

impl SearchFilter {
    pub(crate) fn requests(&self) -> impl Iterator<Item = mtt_search_protocol::SearchFilter> + '_ {
        let all = self.drives.is_all().then_some(None);
        let selected = self.drives.letters().into_iter().map(Some);
        all.into_iter()
            .chain(selected)
            .map(|drive| mtt_search_protocol::SearchFilter {
                is_dir: self.is_dir,
                extensions: self.extensions.clone(),
                drive,
                min_size: self.min_size,
                max_size: self.max_size,
            })
    }
}

impl ServiceFilterSpec {
    pub(crate) fn resolve(self) -> SearchFilter {
        let (is_dir, extensions) = match self.category {
            GlobalSearchCategory::All => (None, Vec::new()),
            GlobalSearchCategory::Files => (Some(false), Vec::new()),
            GlobalSearchCategory::Folders => (Some(true), Vec::new()),
            GlobalSearchCategory::Images => (None, owned(IMAGE_EXTENSIONS)),
            GlobalSearchCategory::Videos => (
                None,
                crate::infrastructure::windows::file_type::video_extensions().to_vec(),
            ),
            GlobalSearchCategory::Audio => (None, owned(AUDIO_EXTENSIONS)),
            GlobalSearchCategory::Documents => (None, owned(DOCUMENT_EXTENSIONS)),
            GlobalSearchCategory::Applications => (Some(false), owned(APPLICATION_EXTENSIONS)),
        };
        SearchFilter {
            is_dir,
            extensions,
            drives: self.drives,
            min_size: self.min_size_bytes,
            max_size: self.max_size_bytes,
        }
    }
}

impl GlobalSearchState {
    pub(crate) fn service_filter(&self) -> ServiceFilterSpec {
        ServiceFilterSpec {
            category: self.category,
            drives: self.drive_filter,
            min_size_bytes: self.min_size_mb.map(|mb| mb * 1024 * 1024),
            max_size_bytes: self.max_size_mb.map(|mb| mb * 1024 * 1024),
            created: if self.engine
                == crate::workers::global_search_worker::SearchEngine::Everything
            {
                (self.created_after, self.created_before)
            } else {
                (None, None)
            },
        }
    }
}

/// Whether `item` meets `filter`, with the service's rules: for matches the
/// service never sees (volumes only the app indexes).
pub(crate) fn item_matches(filter: &SearchFilter, name: &str, is_dir: bool, size: u64) -> bool {
    if filter.is_dir.is_some_and(|wanted| wanted != is_dir) {
        return false;
    }
    if !filter.extensions.is_empty() {
        let extension = std::path::Path::new(name)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        if !extension.is_some_and(|extension| filter.extensions.contains(&extension)) {
            return false;
        }
    }
    is_dir
        || (filter.min_size.is_none_or(|min| size >= min)
            && filter.max_size.is_none_or(|max| size <= max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_map_to_kind_and_extensions() {
        let images = ServiceFilterSpec {
            category: GlobalSearchCategory::Images,
            ..Default::default()
        }
        .resolve();
        assert!(images.extensions.iter().any(|ext| ext == "png"));
        assert_eq!(images.is_dir, None);

        let folders = ServiceFilterSpec {
            category: GlobalSearchCategory::Folders,
            drives: 'D'.into(),
            ..Default::default()
        }
        .resolve();
        assert_eq!(folders.is_dir, Some(true));
        assert_eq!(folders.requests().next().unwrap().drive, Some('D'));
        assert_eq!(
            ServiceFilterSpec::default()
                .resolve()
                .requests()
                .collect::<Vec<_>>(),
            [mtt_search_protocol::SearchFilter::default()]
        );
    }

    #[test]
    fn session_items_follow_the_service_rules() {
        let documents = ServiceFilterSpec {
            category: GlobalSearchCategory::Documents,
            drives: 'e'.into(),
            min_size_bytes: Some(10),
            ..Default::default()
        }
        .resolve();
        assert!(item_matches(&documents, "report.PDF", false, 50));
        assert!(!item_matches(&documents, "report.pdf", false, 5));
        assert!(!item_matches(&documents, "clip.mp4", false, 50));
    }
}
