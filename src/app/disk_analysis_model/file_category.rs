//! Coarse file-type categories by extension, shared by the disk analyzer and
//! the file-list name colors.
use std::collections::HashMap;
use std::sync::OnceLock;

/// Coarse file-type categories used for coloring and the sidebar legend.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum FileCategory {
    Video,
    Images,
    Audio,
    Archives,
    Code,
    Documents,
    System,
    Other,
}

impl FileCategory {
    pub const ALL: [FileCategory; 8] = [
        FileCategory::Video,
        FileCategory::Images,
        FileCategory::Audio,
        FileCategory::Archives,
        FileCategory::Code,
        FileCategory::Documents,
        FileCategory::System,
        FileCategory::Other,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(7)
    }

    /// Lowercase extensions, without the dot, that belong to this category.
    pub fn default_extensions(self) -> &'static [&'static str] {
        match self {
            FileCategory::Video => &[
                "mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "mpg", "mpeg", "ts", "vob",
            ],
            FileCategory::Images => &[
                "jpg", "jpeg", "png", "gif", "bmp", "webp", "svg", "ico", "heic", "heif", "tif",
                "tiff", "raw", "cr2", "nef", "arw", "avif",
            ],
            FileCategory::Audio => &["mp3", "flac", "wav", "aac", "ogg", "m4a", "wma", "opus"],
            FileCategory::Archives => &[
                "zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "iso", "cab",
            ],
            FileCategory::Code => &[
                "rs", "js", "jsx", "tsx", "py", "c", "cpp", "h", "hpp", "cs", "java", "go", "rb",
                "php", "html", "css", "json", "toml", "yml", "yaml", "xml", "sql", "sh", "ps1",
                "lua",
            ],
            FileCategory::Documents => &[
                "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "rtf", "odt",
                "csv", "epub",
            ],
            FileCategory::System => &[
                "sys", "dll", "exe", "msi", "drv", "efi", "mui", "inf", "cat", "msu",
            ],
            FileCategory::Other => &[],
        }
    }

    /// Classify a file by its extension. Directories are classified by their
    /// dominant content category instead (see `AnalysisNode.category`).
    pub fn from_file_name(name: &str) -> FileCategory {
        static BY_EXTENSION: OnceLock<HashMap<&'static str, FileCategory>> = OnceLock::new();
        let ext = name.rsplit('.').next().unwrap_or("");
        if ext.len() == name.len() {
            return FileCategory::Other;
        }
        let ext = ext.to_ascii_lowercase();
        BY_EXTENSION
            .get_or_init(|| {
                // The first category listing an extension wins.
                let mut by_extension = HashMap::new();
                for category in Self::ALL {
                    for &ext in category.default_extensions() {
                        by_extension.entry(ext).or_insert(category);
                    }
                }
                by_extension
            })
            .get(ext.as_str())
            .copied()
            .unwrap_or(FileCategory::Other)
    }
}

#[cfg(test)]
mod tests {
    use super::FileCategory;
    use std::collections::HashSet;

    #[test]
    fn default_extensions_belong_to_one_category() {
        let mut seen = HashSet::new();
        for category in FileCategory::ALL {
            for ext in category.default_extensions() {
                assert!(seen.insert(*ext), "{ext} is listed in two categories");
                assert_eq!(
                    FileCategory::from_file_name(&format!("file.{ext}")),
                    category
                );
            }
        }
    }
}
