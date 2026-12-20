use super::{storage_path_text, AppStateDb};
use rusqlite::params;
use std::path::PathBuf;

impl AppStateDb {
    /// Move existing assignment rows in one transaction. [WRITER]
    pub fn move_tag_assignments(&self, moves: &[(PathBuf, PathBuf, i64)]) -> bool {
        self.move_tag_assignments_checked(moves).is_some()
    }

    /// Some(false) means the UI projected a link that was already gone.
    /// Commit the remaining moves and request a fresh assignment snapshot.
    pub(crate) fn move_tag_assignments_checked(
        &self,
        moves: &[(PathBuf, PathBuf, i64)],
    ) -> Option<bool> {
        let rows: Vec<_> = moves
            .iter()
            .filter_map(|(source, target, id)| {
                let source = storage_path_text(source)?;
                let target = storage_path_text(target)?;
                (source != target).then_some((source, target, *id))
            })
            .collect();
        if rows.is_empty() {
            return Some(true);
        }

        let mut db = self
            .writer
            .lock()
            .inspect_err(|_| log::error!("[TAGS] Failed to acquire writer lock for tag moves"))
            .ok()?;
        let result = (|| -> rusqlite::Result<bool> {
            let tx = db.transaction()?;
            let mut all_present = true;
            {
                let mut remove = tx.prepare(
                    "DELETE FROM file_tag_assignments WHERE file_path = ?1 AND tag_id = ?2",
                )?;
                let mut insert = tx.prepare(
                    "INSERT OR IGNORE INTO file_tag_assignments (file_path, tag_id)
                     SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM file_tags WHERE id = ?2)",
                )?;
                // Resolve all sources before inserting any destination so a
                // swap cannot consume a row just inserted by the same batch.
                let mut destinations = Vec::with_capacity(rows.len());
                for (source, target, id) in rows {
                    if remove.execute(params![source, id])? != 0 {
                        destinations.push((target, id));
                    } else {
                        all_present = false;
                    }
                }
                for (target, id) in destinations {
                    insert.execute(params![target, id])?;
                }
            }
            tx.commit()?;
            Ok(all_present)
        })();
        result
            .inspect_err(|error| log::warn!("[TAGS] Failed to move tag assignments: {error}"))
            .ok()
    }
}
