use super::{AppStateDb, AppStateWriteError};
use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};
use crate::domain::folder_lock::{FolderLock, FolderLockScope, FolderLocks, SubfolderChange};
use crate::domain::grid_preferences::ThumbnailLayout;
use rusqlite::params;
use std::time::Duration;

impl AppStateDb {
    /// Save a folder lock to the database. [WRITER]
    pub fn save_folder_lock(
        &self,
        path: &str,
        lock: &FolderLock,
    ) -> Result<(), AppStateWriteError> {
        let change = if lock.scope == FolderLockScope::Descendants {
            SubfolderChange::Clear
        } else {
            SubfolderChange::Keep
        };
        self.write_folder_lock(path, Some(lock), change)
    }

    /// Remove a folder lock. [WRITER]
    pub fn remove_folder_lock(&self, path: &str) -> Result<(), AppStateWriteError> {
        self.write_folder_lock(path, None, SubfolderChange::Clear)
    }

    /// Remove a detached tree rule without rewriting its root's preferences.
    pub(crate) fn remove_subfolder_lock(&self, path: &str) -> Result<(), AppStateWriteError> {
        let mut db = self
            .writer
            .lock()
            .map_err(|_| AppStateWriteError::WriterLockPoisoned)?;
        Self::with_busy_timeout(&mut db, Duration::ZERO, |db| {
            db.execute("DELETE FROM subfolder_locks WHERE path = ?", [path])
        })?;
        Ok(())
    }

    /// Preserve the original tree view and update its root in a single commit.
    pub(crate) fn write_folder_lock(
        &self,
        path: &str,
        view: Option<&FolderLock>,
        subfolders: SubfolderChange,
    ) -> Result<(), AppStateWriteError> {
        let mut db = self
            .writer
            .lock()
            .map_err(|_| AppStateWriteError::WriterLockPoisoned)?;
        Self::with_busy_timeout(&mut db, Duration::ZERO, |db| {
            let tx = db.transaction()?;
            match subfolders {
                SubfolderChange::Keep => {}
                SubfolderChange::Separate => {
                    let copied = tx.execute(
                        "INSERT OR REPLACE INTO subfolder_locks
                            (path, view_mode, sort_mode, sort_descending, folders_position,
                             group_mode, group_descending, grid_layout)
                         SELECT path, view_mode, sort_mode, sort_descending, folders_position,
                                group_mode, group_descending, grid_layout
                         FROM folder_locks WHERE path = ? AND scope = 'descendants'",
                        [path],
                    )?;
                    if copied == 0 {
                        return Err(rusqlite::Error::QueryReturnedNoRows);
                    }
                }
                SubfolderChange::Clear => {
                    tx.execute("DELETE FROM subfolder_locks WHERE path = ?", [path])?;
                }
            }
            if let Some(view) = view {
                let position = match view.folders_position {
                    FoldersPosition::First => "first",
                    FoldersPosition::Last => "last",
                    FoldersPosition::Mixed => "mixed",
                };
                tx.execute(
                    "INSERT OR REPLACE INTO folder_locks
                         (path, view_mode, sort_mode, sort_descending, folders_position,
                          group_mode, group_descending, scope, grid_layout)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    params![
                        path,
                        view.view_mode.preference_value(),
                        view.sort_mode.preference_value(),
                        view.sort_descending.to_string(),
                        position,
                        view.group_mode.preference_value(),
                        view.group_descending.to_string(),
                        view.scope.preference_value(),
                        view.grid_layout.map(ThumbnailLayout::preference_value),
                    ],
                )?;
            } else {
                tx.execute("DELETE FROM folder_locks WHERE path = ?", [path])?;
            }
            tx.commit()
        })?;
        Ok(())
    }

    /// Load all folder locks at startup. [READER]
    pub fn get_all_folder_locks(&self) -> FolderLocks {
        let mut results = FolderLocks::default();
        let db = match self.reader.lock() {
            Ok(db) => db,
            Err(e) => {
                log::error!("[FOLDER-LOCK] Failed to acquire reader lock: {:?}", e);
                return results;
            }
        };
        let mut stmt = match db.prepare(
            "SELECT path, view_mode, sort_mode, sort_descending, folders_position,
                    group_mode, group_descending, scope, grid_layout, 0
             FROM folder_locks
             UNION ALL
             SELECT path, view_mode, sort_mode, sort_descending, folders_position,
                    group_mode, group_descending, 'descendants', grid_layout, 1
             FROM subfolder_locks",
        ) {
            Ok(s) => s,
            Err(e) => {
                log::error!("[FOLDER-LOCK] Failed to prepare SELECT statement: {:?}", e);
                return results;
            }
        };
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, bool>(9)?,
            ))
        });
        if let Ok(rows) = rows {
            for row in rows.flatten() {
                let (
                    path,
                    view_mode_s,
                    sort_mode_s,
                    sort_desc_s,
                    folders_pos_s,
                    group_mode_s,
                    group_desc_s,
                    scope_s,
                    grid_layout_s,
                    subfolders_only,
                ) = row;
                let view_mode = ViewMode::from_preference(&view_mode_s);
                let sort_mode = SortMode::from_preference(&sort_mode_s);
                let sort_descending = sort_desc_s == "true";
                let folders_position = match folders_pos_s.as_str() {
                    "last" => FoldersPosition::Last,
                    "mixed" => FoldersPosition::Mixed,
                    _ => FoldersPosition::First,
                };
                let target = if subfolders_only {
                    &mut results.subfolders
                } else {
                    &mut results.local
                };
                target.insert(
                    path,
                    FolderLock {
                        view_mode,
                        grid_layout: grid_layout_s
                            .as_deref()
                            .map(ThumbnailLayout::from_preference),
                        sort_mode,
                        sort_descending,
                        folders_position,
                        group_mode: GroupMode::from_preference(&group_mode_s),
                        group_descending: group_desc_s == "true",
                        scope: FolderLockScope::from_preference(&scope_s),
                    },
                );
            }
        }
        log::info!("[FOLDER-LOCK] Loaded {} folder views", results.len());
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_lock() -> FolderLock {
        FolderLock {
            view_mode: ViewMode::Grid,
            grid_layout: Some(ThumbnailLayout::Gallery),
            sort_mode: SortMode::Name,
            sort_descending: false,
            folders_position: FoldersPosition::First,
            group_mode: GroupMode::Type,
            group_descending: true,
            scope: FolderLockScope::CurrentFolder,
        }
    }

    #[test]
    fn failed_folder_lock_save_does_not_create_persisted_state() {
        let temp = tempfile::tempdir().unwrap();
        let db = AppStateDb::new(temp.path().to_path_buf()).unwrap();
        {
            let writer = db.writer.lock().unwrap();
            writer
                .execute_batch(
                    "CREATE TRIGGER fail_folder_lock_insert
                     BEFORE INSERT ON folder_locks
                     BEGIN
                         SELECT RAISE(FAIL, 'forced folder lock failure');
                     END;",
                )
                .unwrap();
        }

        assert!(db.save_folder_lock("C:\\Locked", &sample_lock()).is_err());
        assert!(db.get_all_folder_locks().is_empty());
    }

    #[test]
    fn failed_folder_lock_remove_preserves_persisted_state() {
        let temp = tempfile::tempdir().unwrap();
        let db = AppStateDb::new(temp.path().to_path_buf()).unwrap();
        db.save_folder_lock("C:\\Locked", &sample_lock()).unwrap();
        {
            let writer = db.writer.lock().unwrap();
            writer
                .execute_batch(
                    "CREATE TRIGGER fail_folder_lock_delete
                     BEFORE DELETE ON folder_locks
                     BEGIN
                         SELECT RAISE(FAIL, 'forced folder unlock failure');
                     END;",
                )
                .unwrap();
        }

        assert!(db.remove_folder_lock("C:\\Locked").is_err());
        assert!(db.get_all_folder_locks().local.contains_key("C:\\Locked"));
    }

    #[test]
    fn folder_lock_save_does_not_wait_for_external_sqlite_lock() {
        let temp = tempfile::tempdir().unwrap();
        let db = AppStateDb::new(temp.path().to_path_buf()).unwrap();
        let external = rusqlite::Connection::open(temp.path().join("app_state.db")).unwrap();
        external.execute("BEGIN IMMEDIATE", []).unwrap();
        let started = std::time::Instant::now();

        assert!(db.save_folder_lock("C:\\Locked", &sample_lock()).is_err());
        assert!(started.elapsed() < Duration::from_millis(100));
        external.execute("ROLLBACK", []).unwrap();
    }

    #[test]
    fn grid_layout_round_trips_for_each_lock_without_changing_other_settings() {
        let db = AppStateDb::new_in_memory().unwrap();
        for layout in [
            ThumbnailLayout::Normal,
            ThumbnailLayout::Compact,
            ThumbnailLayout::Gallery,
            ThumbnailLayout::Square,
        ] {
            let mut lock = sample_lock();
            lock.grid_layout = Some(layout);
            db.save_folder_lock("C:\\", &lock).unwrap();
            let locks = db.get_all_folder_locks();
            let saved = &locks.local["C:\\"];
            assert_eq!(saved.grid_layout, Some(layout));
            assert_eq!(saved.view_mode, ViewMode::Grid);
            assert_eq!(saved.sort_mode, lock.sort_mode);
            assert_eq!(saved.group_mode, lock.group_mode);
        }
    }

    #[test]
    fn descendant_scope_round_trips() {
        let db = AppStateDb::new_in_memory().unwrap();
        let mut lock = sample_lock();
        lock.scope = FolderLockScope::Descendants;

        db.save_folder_lock("C:\\Locked", &lock).unwrap();

        let locks = db.get_all_folder_locks().local;
        assert_eq!(
            locks.get("C:\\Locked").unwrap().scope,
            FolderLockScope::Descendants
        );
        assert_eq!(locks.get("C:\\Locked").unwrap().group_mode, GroupMode::Type);
        assert!(locks.get("C:\\Locked").unwrap().group_descending);
        assert_eq!(
            locks["C:\\Locked"].grid_layout,
            Some(ThumbnailLayout::Gallery)
        );
    }

    #[test]
    fn migration_preserves_old_locks_as_current_folder_scope() {
        let db = AppStateDb::new_in_memory().unwrap();
        {
            let writer = db.writer.lock().unwrap();
            writer
                .execute_batch(
                    "DROP TABLE folder_locks;
                     CREATE TABLE folder_locks (
                         path TEXT PRIMARY KEY,
                         view_mode TEXT NOT NULL,
                         sort_mode TEXT NOT NULL,
                         sort_descending TEXT NOT NULL,
                         folders_position TEXT NOT NULL
                     );
                     INSERT INTO folder_locks
                         (path, view_mode, sort_mode, sort_descending, folders_position)
                     VALUES
                         ('C:\\OldLock', 'grid', 'name', 'false', 'first');",
                )
                .unwrap();
            AppStateDb::run_migrations(&writer).unwrap();
        }

        let locks = db.get_all_folder_locks().local;
        assert_eq!(
            locks.get("C:\\OldLock").unwrap().scope,
            FolderLockScope::CurrentFolder
        );
        assert_eq!(
            locks.get("C:\\OldLock").unwrap().group_mode,
            GroupMode::None
        );
        assert!(!locks.get("C:\\OldLock").unwrap().group_descending);
        assert_eq!(locks["C:\\OldLock"].grid_layout, None);
    }
}
