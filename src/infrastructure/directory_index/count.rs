use super::{DirectoryIndex, DIRECTORY_INDEX_FORMAT_VERSION};
use std::path::Path;

impl DirectoryIndex {
    /// Only used to size the first batch. A busy index can skip the hint.
    /// Listing the files still requires the normal freshness and metadata checks.
    pub(crate) fn file_count_hint(&self, dir: &Path) -> Option<usize> {
        let conn = self.conn.try_lock()?;
        let mut query = conn
            .prepare_cached(
                "SELECT file_count FROM directory_index WHERE dir_path = ? AND format_version = ?",
            )
            .ok()?;
        query
            .query_row(
                rusqlite::params![dir.to_string_lossy(), DIRECTORY_INDEX_FORMAT_VERSION],
                |row| row.get(0),
            )
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hint_only_reads_current_directory_metadata_and_skips_contention() {
        let index = DirectoryIndex::open(Path::new(":memory:")).unwrap();
        let dir = Path::new("folder");
        assert_eq!(index.file_count_hint(dir), None);
        {
            let conn = index.conn.lock();
            conn.execute(
                "INSERT INTO directory_index
                 (dir_path, file_count, total_size, last_scan_time, scan_duration_ms, format_version)
                 VALUES ('folder', 100000, 0, 0, 0, ?), ('legacy', 12, 0, 0, 0, 0)",
                [DIRECTORY_INDEX_FORMAT_VERSION],
            )
            .unwrap();
            assert_eq!(index.file_count_hint(dir), None);
        }
        assert_eq!(index.file_count_hint(dir), Some(100_000));
        assert_eq!(index.file_count_hint(Path::new("legacy")), None);
    }
}
