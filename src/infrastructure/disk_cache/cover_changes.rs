//! Link composed artwork to the encoded thumbnail that supplied its pixels.
//! Only writes to a known cover need to wake the UI. No source-drive access.
use super::{ThumbnailDiskCache, ThumbnailSource};
use crate::domain::folder_preview_validity::{FolderPreviewRequests, FolderPreviewValidity};
use lru::LruCache;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

mod extractions;
mod ts;
use extractions::FileExtractions;
pub(crate) use extractions::ThumbnailExtraction;

#[cfg(test)]
mod tests;

struct TrackedCover {
    folder: PathBuf,
    // None subscribes a placeholder to the first successful thumbnail.
    hash: Option<[u8; 32]>,
    retries: Option<(ThumbnailSource, u8)>,
}

pub(super) struct CoverChanges {
    // A late write for a former placeholder must not hide a change to the
    // current cover before the UI drains both notifications.
    changed: HashMap<(PathBuf, PathBuf), Option<FolderPreviewValidity>>,
    // A texture can precede its first successful write, or outlive a late
    // disk invalidation. Retain just the most recent dependencies in memory.
    tracked: LruCache<PathBuf, TrackedCover>,
    // A watched .ts can change type without changing any source timestamp.
    // Hide its saved pixels until the cache worker retires them or a fresh
    // extraction commits, whichever happens first.
    stale_ts: LruCache<PathBuf, ()>,
    files: FileExtractions,
    covers: FolderPreviewRequests,
}

impl Default for CoverChanges {
    fn default() -> Self {
        Self {
            changed: HashMap::new(),
            tracked: LruCache::new(NonZeroUsize::new(2048).unwrap()),
            stale_ts: LruCache::new(NonZeroUsize::new(2048).unwrap()),
            files: FileExtractions::default(),
            covers: FolderPreviewRequests::default(),
        }
    }
}

impl CoverChanges {
    pub(super) fn tracks_cover(&self, cover: &Path) -> bool {
        // On a cold load the file worker can finish before the composer has
        // registered either its first preview or a placeholder.
        self.tracked.contains(cover) || self.covers.has_live_request(cover)
    }

    pub(super) fn wait_for_cover(&mut self, folder: &Path, cover: &Path) {
        self.track_cover(folder, cover, None);
    }

    pub(super) fn observe_cached_cover(
        &mut self,
        folder: &Path,
        cover: &Path,
        hash: Option<[u8; 32]>,
    ) {
        // A speculative read may finish after a commit or while a placeholder
        // is waiting. Only initialize missing state; never roll it back.
        if self.tracked.get(cover).is_none() {
            self.track_cover(folder, cover, hash);
        }
    }

    pub(super) fn track_cover(&mut self, folder: &Path, cover: &Path, hash: Option<[u8; 32]>) {
        if self
            .tracked
            .get(cover)
            .is_some_and(|entry| entry.folder == folder && entry.hash == hash)
        {
            return;
        }
        self.tracked.put(
            cover.to_path_buf(),
            TrackedCover {
                folder: folder.to_path_buf(),
                hash,
                retries: None,
            },
        );
    }

    /// A path invalidation also retires queued writes below a moved or
    /// replaced directory, including jobs that have no SQLite row yet.
    pub(super) fn cancel_extractions_under(&mut self, path: &Path) {
        self.files.cancel_under(path);
        self.covers.retain(|candidate| !candidate.starts_with(path));
    }

    pub(super) fn record(
        &mut self,
        folders: Vec<PathBuf>,
        cover: &Path,
        hash: Option<[u8; 32]>,
        extraction: Option<&ThumbnailExtraction>,
    ) -> bool {
        if !self.stale_ts.is_empty() {
            // The watcher can retire a job between its last check and COMMIT.
            // Do not publish its hash or cancel a newer cover extraction.
            if self.stale_ts.contains(cover) && extraction.is_some_and(|job| !job.is_current()) {
                return false;
            }
            // An untracked rename can commit without computing a cover hash.
            self.stale_ts.pop(cover);
        }
        self.covers.invalidate(cover);
        self.files.record(cover, extraction);
        self.notify_dependents(folders, cover, hash);
        if let Some(ThumbnailExtraction::Cover { preview, .. }) = extraction {
            // The extraction token has retired, but WebP composition and
            // the first preview transaction may still be outstanding.
            if let Some(folder) = cover.parent() {
                self.observe_cached_cover(folder, cover, hash);
                // This request is already composing the committed pixels.
                // A subsequent file write replaces the producer with None.
                if !self.changed.is_empty() {
                    if let Some(producer) = self.changed.get_mut(&(folder.into(), cover.into())) {
                        *producer = Some(preview.clone());
                    }
                }
            }
        }
        true
    }

    pub(super) fn notify_dependents(
        &mut self,
        folders: Vec<PathBuf>,
        cover: &Path,
        hash: Option<[u8; 32]>,
    ) {
        for folder in folders {
            self.changed.insert((folder, cover.to_path_buf()), None);
        }
        if let Some(entry) = self.tracked.peek_mut(cover) {
            if hash.is_none() || entry.hash != hash {
                self.changed
                    .insert((entry.folder.clone(), cover.to_path_buf()), None);
                if entry.hash.is_none() && hash.is_some() {
                    // A placeholder subscription is consumed by its first write.
                    self.tracked.pop(cover);
                } else {
                    entry.hash = hash;
                    entry.retries = None;
                }
            }
        }
    }
}

impl ThumbnailDiskCache {
    pub(crate) fn begin_thumbnail_extraction(&self, path: &Path) -> ThumbnailExtraction {
        self.cover_changes.lock().files.begin(path)
    }

    pub(crate) fn begin_manual_thumbnail(&self, path: &Path) -> ThumbnailExtraction {
        ThumbnailExtraction::Manual(self.cover_changes.lock().files.tracker(path))
    }

    pub(crate) fn begin_cover_extraction(
        &self,
        path: &Path,
        preview: FolderPreviewValidity,
    ) -> ThumbnailExtraction {
        ThumbnailExtraction::Cover {
            extraction: self.cover_changes.lock().covers.begin(path),
            preview,
        }
    }

    /// No extraction runs for an offline folder. Subscribe under the same
    /// lock as file commits without losing a previously displayed version.
    pub(crate) fn observe_offline_cover(
        &self,
        folder: &Path,
        cover: &Path,
        preview: &FolderPreviewValidity,
    ) {
        let mut changes = self.cover_changes.lock();
        if preview.is_current() {
            changes.observe_cached_cover(folder, cover, None);
        }
    }

    /// A cached file thumbnail may be used for the very first composition.
    /// Keep tracking it when the extraction token goes out of scope, before
    /// the preview writer has finished encoding and storing the artwork.
    pub(crate) fn observe_cover_thumbnail(
        &self,
        folder: &Path,
        cover: &Path,
        hash: [u8; 32],
        extraction: &ThumbnailExtraction,
    ) -> bool {
        let mut changes = self.cover_changes.lock();
        if !extraction.is_current() {
            return false;
        }
        changes.observe_cached_cover(folder, cover, Some(hash));
        true
    }

    /// Register only while this extraction is current. A commit racing this
    /// call either wakes the folder or has already made the placeholder stale.
    pub(crate) fn wait_for_cover_thumbnail(
        &self,
        folder: &Path,
        cover: &Path,
        extraction: &ThumbnailExtraction,
    ) -> bool {
        let mut changes = self.cover_changes.lock();
        if !extraction.is_current() {
            return false;
        }
        changes.wait_for_cover(folder, cover);
        true
    }

    pub(crate) fn retry_waiting_cover(&self, cover: &Path, source: ThumbnailSource) -> bool {
        let mut changes = self.cover_changes.lock();
        let Some(entry) = changes.tracked.get_mut(cover) else {
            return false;
        };
        if entry.hash.is_some() {
            return false;
        }
        // Two-second retries must span the three-second stability check.
        // A later edit at the same path gets its own limited set of attempts.
        let (version, attempts) = entry.retries.get_or_insert((source, 0));
        if *version != source {
            *version = source;
            *attempts = 0;
        }
        if *attempts >= 3 {
            return false;
        }
        *attempts += 1;
        true
    }

    pub(crate) fn take_changed_covers(&self) -> HashSet<(PathBuf, PathBuf)> {
        let changes = std::mem::take(&mut self.cover_changes.lock().changed);
        // The UI drains notifications before preview results. Never cancel
        // the producer itself; restore the notification if it was superseded.
        changes
            .into_iter()
            .filter_map(|(key, producer)| {
                (!producer.is_some_and(|job| job.is_current())).then_some(key)
            })
            .collect()
    }

    pub(crate) fn has_changed_covers(&self) -> bool {
        !self.cover_changes.lock().changed.is_empty()
    }

    /// Check dependencies only when a saturated queue or busy database would
    /// otherwise discard file pixels that have already reached the grid.
    pub(crate) fn is_folder_cover(&self, path: &Path) -> bool {
        if self.cover_changes.lock().tracks_cover(path) {
            return true;
        }
        Self::has_stored_cover(&self.reader.lock(), path).unwrap_or(false)
    }

    pub(super) fn has_stored_cover(db: &Connection, path: &Path) -> rusqlite::Result<bool> {
        db.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM folder_preview_covers WHERE cover_path = ?)",
        )?
        .query_row([path.to_string_lossy()], |row| row.get(0))
    }

    /// An uncached replacement has no hash yet. Keep its dependency so the
    /// first thumbnail written at the destination also wakes the folder.
    pub(super) fn update_cover_version(
        db: &Connection,
        cover: &Path,
        hash: Option<&[u8; 32]>,
    ) -> rusqlite::Result<Vec<PathBuf>> {
        let mut statement = db.prepare_cached(
            "UPDATE folder_preview_covers SET cover_hash = ?2
             WHERE cover_path = ?1 AND (?2 IS NULL OR cover_hash IS NOT ?2)
             RETURNING folder_path",
        )?;
        let rows = statement.query_map(params![cover.to_string_lossy(), hash], |row| {
            row.get::<_, String>(0).map(PathBuf::from)
        })?;
        let folders = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        if hash.is_none() {
            // Legacy variants have NULL hashes too. They would otherwise
            // match the missing version and revive artwork for the old file.
            for folder in &folders {
                db.execute(
                    "DELETE FROM folder_preview_variants WHERE folder_path = ? AND cover_hash IS NULL",
                    [folder.to_string_lossy()],
                )?;
            }
        }
        Ok(folders)
    }

    /// Validation of a RAM snapshot must also notice a thumbnail replaced
    /// by another window, even when the file's metadata stayed identical.
    pub(crate) fn folder_cover_version(&self, folder: &Path, cover: &Path) -> Option<[u8; 32]> {
        // The preview and its version become unavailable together, even if
        // the next writer still has to apply the removal to SQLite.
        if self.folder_preview_removal_pending(folder) || self.ts_thumbnail_is_stale(cover) {
            return None;
        }
        self.reader
            .lock()
            .prepare_cached(
                "SELECT cover_hash FROM folder_preview_covers
                 WHERE folder_path = ?1 AND cover_path = ?2",
            )
            .ok()?
            .query_row(
                params![folder.to_string_lossy(), cover.to_string_lossy()],
                |row| row.get(0),
            )
            .ok()
    }

    /// Read the encoded bytes under the caller's writer transaction.
    pub(super) fn stored_thumbnail_hash(
        db: &Connection,
        cover: &Path,
    ) -> rusqlite::Result<Option<[u8; 32]>> {
        db.prepare_cached("SELECT data FROM thumbnails WHERE id = ?1")?
            .query_row([Self::hash_path(cover)], |row| {
                Ok(*blake3::hash(row.get_ref(0)?.as_blob()?).as_bytes())
            })
            .optional()
    }
}
