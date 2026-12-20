use super::super::thumbnail_freshness::{modified_nanos, ThumbnailSource};
use std::path::{Path, PathBuf};

/// Exact source identity attached to preview pixels. Fingerprints read from
/// SQLite remain snapshots until background source validation completes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderPreviewSource {
    folder: PathBuf,
    cover: Option<PathBuf>,
    fingerprint: String,
    pub(crate) cover_hash: Option<[u8; 32]>,
}

impl FolderPreviewSource {
    /// Reconstructs the identity stored with cached pixels, without filesystem I/O.
    /// It is only a snapshot until `capture`/`is_current` validates it.
    pub(crate) fn from_cached_fingerprint(
        folder: &Path,
        cover: Option<&Path>,
        fingerprint: String,
        cover_hash: Option<[u8; 32]>,
    ) -> Self {
        Self {
            folder: folder.to_path_buf(),
            cover: cover.map(Path::to_path_buf),
            fingerprint,
            cover_hash,
        }
    }

    pub(crate) fn matches_paths(&self, folder: &Path, cover: Option<&Path>) -> bool {
        self.folder == folder && self.cover.as_deref() == cover
    }

    pub fn capture(folder: &Path, cover: Option<&Path>) -> Option<Self> {
        Self::capture_with_cover_metadata(folder, cover).map(|(source, _)| source)
    }

    /// The thumbnail lookup must use the metadata read for the fingerprint.
    /// Avoid a second metadata request to the source drive on a cache miss.
    pub(crate) fn capture_with_cover_metadata(
        folder: &Path,
        cover: Option<&Path>,
    ) -> Option<(Self, Option<ThumbnailSource>)> {
        let mut hash = blake3::Hasher::new();
        let mut cover_metadata = None;
        for (index, path) in std::iter::once(folder).chain(cover).enumerate() {
            let metadata = std::fs::metadata(path).ok()?;
            let modified = metadata.modified().ok()?;
            if index == 0 {
                if !metadata.is_dir() {
                    return None;
                }
            } else if metadata.is_file() {
                cover_metadata = Some(ThumbnailSource::from_metadata(&metadata, modified));
            } else {
                return None;
            }
            hash.update(path.to_string_lossy().as_bytes());
            hash.update(&[0]);
            hash.update(&metadata.len().to_le_bytes());
            hash.update(&modified_nanos(modified).to_le_bytes());
            if let Ok(created) = metadata.created() {
                hash.update(&modified_nanos(created).to_le_bytes());
            }
        }
        let source = Self {
            folder: folder.to_path_buf(),
            cover: cover.map(Path::to_path_buf),
            fingerprint: hash.finalize().to_hex().to_string(),
            cover_hash: None,
        };
        Some((source, cover_metadata))
    }

    pub(super) fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub(super) fn cover(&self) -> Option<&Path> {
        self.cover.as_deref()
    }

    pub fn is_current(&self) -> bool {
        Self::capture(&self.folder, self.cover.as_deref())
            .is_some_and(|source| source.fingerprint == self.fingerprint)
    }
}

#[cfg(test)]
mod tests;
