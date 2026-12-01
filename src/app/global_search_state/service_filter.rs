//! The search filters the service applies before paging, so every page and
//! the total only hold matches of the chosen category, drive and size.
//! Created-date and tag filters stay in the app: the index has neither.

use mtt_search_protocol::{SearchFilter, SearchResultItem};

use super::{GlobalSearchCategory, GlobalSearchState};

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
    pub drive: Option<char>,
    pub min_size_bytes: Option<u64>,
    pub max_size_bytes: Option<u64>,
}

impl Default for ServiceFilterSpec {
    fn default() -> Self {
        Self {
            category: GlobalSearchCategory::All,
            drive: None,
            min_size_bytes: None,
            max_size_bytes: None,
        }
    }
}

fn owned(extensions: &[&str]) -> Vec<String> {
    extensions
        .iter()
        .map(|extension| extension.to_string())
        .collect()
}

impl ServiceFilterSpec {
    pub fn to_protocol(self) -> SearchFilter {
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
            drive: self.drive,
            min_size: self.min_size_bytes,
            max_size: self.max_size_bytes,
        }
    }
}

impl GlobalSearchState {
    pub(crate) fn service_filter(&self) -> ServiceFilterSpec {
        ServiceFilterSpec {
            category: self.category,
            drive: self.drive_filter,
            min_size_bytes: self.min_size_mb.map(|mb| mb * 1024 * 1024),
            max_size_bytes: self.max_size_mb.map(|mb| mb * 1024 * 1024),
        }
    }
}

/// Whether `item` meets `filter`, with the service's rules: for matches the
/// service never sees (volumes only the app indexes).
pub(crate) fn item_matches(filter: &SearchFilter, item: &SearchResultItem) -> bool {
    if filter.is_dir.is_some_and(|wanted| wanted != item.is_dir) {
        return false;
    }
    if let Some(drive) = filter.drive {
        let item_drive = item
            .full_path
            .chars()
            .next()
            .map(|c| c.to_ascii_uppercase());
        if item_drive != Some(drive.to_ascii_uppercase()) {
            return false;
        }
    }
    if !filter.extensions.is_empty() {
        let extension = std::path::Path::new(&item.full_path)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        if !extension.is_some_and(|extension| filter.extensions.contains(&extension)) {
            return false;
        }
    }
    item.is_dir
        || (filter.min_size.is_none_or(|min| item.size >= min)
            && filter.max_size.is_none_or(|max| item.size <= max))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, is_dir: bool, size: u64) -> SearchResultItem {
        SearchResultItem {
            name: path.rsplit('\\').next().unwrap_or(path).into(),
            full_path: path.into(),
            is_dir,
            size,
        }
    }

    #[test]
    fn categories_map_to_kind_and_extensions() {
        let images = ServiceFilterSpec {
            category: GlobalSearchCategory::Images,
            ..Default::default()
        }
        .to_protocol();
        assert!(images.extensions.iter().any(|ext| ext == "png"));
        assert_eq!(images.is_dir, None);

        let folders = ServiceFilterSpec {
            category: GlobalSearchCategory::Folders,
            drive: Some('D'),
            ..Default::default()
        }
        .to_protocol();
        assert_eq!(folders.is_dir, Some(true));
        assert_eq!(folders.drive, Some('D'));
        assert_eq!(
            ServiceFilterSpec::default().to_protocol(),
            SearchFilter::default()
        );
    }

    #[test]
    fn session_items_follow_the_service_rules() {
        let documents = ServiceFilterSpec {
            category: GlobalSearchCategory::Documents,
            drive: Some('e'),
            min_size_bytes: Some(10),
            ..Default::default()
        }
        .to_protocol();
        assert!(item_matches(
            &documents,
            &item(r"E:\Docs\report.PDF", false, 50)
        ));
        assert!(!item_matches(
            &documents,
            &item(r"E:\Docs\report.pdf", false, 5)
        ));
        assert!(!item_matches(
            &documents,
            &item(r"F:\Docs\report.pdf", false, 50)
        ));
        assert!(!item_matches(
            &documents,
            &item(r"E:\Docs\clip.mp4", false, 50)
        ));
    }
}
