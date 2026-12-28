//! Watched TS replacements can change type without changing the file version.
use super::{Path, ThumbnailDiskCache};
use crate::infrastructure::windows::mpeg_ts::has_ts_extension;

impl ThumbnailDiskCache {
    /// Retire pending encoders immediately, without SQLite work on the UI thread.
    #[cfg(any(feature = "notify-watcher", test))]
    pub(crate) fn invalidate_ts_thumbnail(&self, path: &Path) {
        let mut changes = self.cover_changes.lock();
        changes.files.record(path, None);
        changes.covers.invalidate(path);
        changes.stale_ts.put(path.to_owned(), ());
    }

    pub(crate) fn ts_thumbnail_is_stale(&self, path: &Path) -> bool {
        has_ts_extension(path) && self.cover_changes.lock().stale_ts.contains(path)
    }

    /// Persist the invalidation even if the new file is TypeScript and will
    /// never produce another thumbnail. Return whether a folder needs a repaint.
    pub(crate) fn retire_stale_ts_thumbnail(&self, path: &Path) -> rusqlite::Result<bool> {
        if !self.ts_thumbnail_is_stale(path) {
            return Ok(false);
        }
        let mut db = self.write_lock();
        // A fresh encoder may have committed while we waited for the writer.
        if !self.ts_thumbnail_is_stale(path) {
            return Ok(false);
        }
        let tx = self.begin_update(&mut db)?;
        tx.execute(
            "DELETE FROM thumbnails WHERE id = ?",
            [Self::hash_path(path)],
        )?;
        let changed = Self::update_cover_version(&tx, path, None)?;
        tx.commit()?;
        let mut changes = self.cover_changes.lock();
        changes.stale_ts.pop(path);
        // Keep the dependency and any extraction begun after the watcher event.
        changes.notify_dependents(changed, path, None);
        Ok(!changes.changed.is_empty())
    }
}
