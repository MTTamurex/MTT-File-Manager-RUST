//! One row per search so separate windows cannot overwrite each other's lists.
use super::{AppStateDb, AppStateWriteError};
use rusqlite::{params, Connection};

pub(super) fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS saved_searches (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            name_key TEXT NOT NULL UNIQUE,
            definition TEXT NOT NULL
        );",
    )
}

pub(crate) struct Record {
    pub id: i64,
    pub name: String,
    pub definition: String,
}

impl AppStateDb {
    pub(crate) fn saved_searches(&self) -> rusqlite::Result<Vec<Record>> {
        let db = self
            .reader
            .lock()
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
        let mut statement =
            db.prepare("SELECT id, name, definition FROM saved_searches ORDER BY name_key")?;
        let rows = statement.query_map([], |row| {
            Ok(Record {
                id: row.get(0)?,
                name: row.get(1)?,
                definition: row.get(2)?,
            })
        })?;
        rows.collect()
    }

    /// A name collision must never replace an existing definition.
    pub(crate) fn insert_saved_search(
        &self,
        name: &str,
        definition: &str,
    ) -> Result<bool, AppStateWriteError> {
        let name = name.trim();
        let db = self
            .writer
            .lock()
            .map_err(|_| AppStateWriteError::WriterLockPoisoned)?;
        let inserted = db.execute(
            "INSERT INTO saved_searches (name, name_key, definition) VALUES (?, ?, ?)
             ON CONFLICT(name_key) DO NOTHING",
            params![name, name.to_lowercase(), definition],
        )?;
        Ok(inserted == 1)
    }

    pub(crate) fn remove_saved_search(&self, id: i64) -> Result<(), AppStateWriteError> {
        let db = self
            .writer
            .lock()
            .map_err(|_| AppStateWriteError::WriterLockPoisoned)?;
        db.execute("DELETE FROM saved_searches WHERE id = ?", [id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_names_are_unique_and_stale_ids_cannot_remove_a_replacement() {
        let db = AppStateDb::new_in_memory().unwrap();
        assert!(db.insert_saved_search("  Revisão ", "first").unwrap());
        assert!(!db.insert_saved_search("REVISÃO", "other").unwrap());
        let entries = db.saved_searches().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Revisão");
        assert_eq!(entries[0].definition, "first");
        db.remove_saved_search(entries[0].id).unwrap();
        assert!(db.insert_saved_search("Revisão", "new").unwrap());
        db.remove_saved_search(entries[0].id).unwrap();
        assert_eq!(db.saved_searches().unwrap()[0].definition, "new");
    }
}
