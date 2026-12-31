//! Persistent SQLite store for user settings and app state.
//!
//! Manages: user_preferences, folder_locks, pinned_folders, folder_covers,
//! organizer rules, operation history and conflict records.
//! Connection management, ACL hardening, and PRAGMA setup are delegated to
//! `crate::infrastructure::db_utils`.

use rusqlite::{params, Connection, TransactionBehavior};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::db_utils;

mod auto_tag_rules;
mod cleanup;
mod column_widths;
mod conditional_preferences;
mod file_entry_cache;
mod file_tags;
mod folder_covers;
mod folder_groups;
mod folder_locks;
pub(crate) mod gc;
mod organizer_conflict_registration;
mod organizer_conflict_resolutions;
mod organizer_conflicts;
mod organizer_operation_schema;
mod organizer_operations;
mod organizer_pause;
mod organizer_rules;
mod pinned_folders;
mod preferences;
pub(crate) mod saved_searches;

pub use folder_covers::{FolderCoverReadOutcome, FolderCoverRemoveOutcome};
pub use organizer_conflicts::{
    OrganizerConflictDbError, OrganizerConflictRecord, OrganizerConflictRegistration,
};
pub use organizer_operations::{
    OrganizerOperationDbError, OrganizerOperationRecord, DEFAULT_ORGANIZER_HISTORY_RETENTION_DAYS,
    MAX_ORGANIZER_HISTORY_RETENTION_DAYS, MIN_ORGANIZER_HISTORY_RETENTION_DAYS,
};
pub use organizer_rules::OrganizerRuleDbError;
pub use preferences::PreferenceWriteOutcome;

fn process_creation_time(process_id: u32) -> windows::core::Result<u64> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) }?;
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let result =
        unsafe { GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user) };
    unsafe {
        let _ = CloseHandle(process);
    }
    result?;
    Ok(((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64)
}

fn process_owner_id() -> String {
    let process_id = std::process::id();
    let creation_time = process_creation_time(process_id).unwrap_or_default();
    format!("{process_id}:{creation_time}")
}

fn process_owner_is_active(owner_id: &str) -> bool {
    let Some((process_id, creation_time)) = owner_id.split_once(':') else {
        return false;
    };
    let (Ok(process_id), Ok(creation_time)) =
        (process_id.parse::<u32>(), creation_time.parse::<u64>())
    else {
        return false;
    };
    match process_creation_time(process_id) {
        Ok(actual_creation_time) => actual_creation_time == creation_time,
        Err(error)
            if error.code() == windows::Win32::Foundation::ERROR_INVALID_PARAMETER.to_hresult() =>
        {
            false
        }
        Err(_) => true,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AppStateWriteError {
    #[error("app-state database writer lock is poisoned")]
    WriterLockPoisoned,
    #[error("saved tab group workspace state is invalid or too large")]
    InvalidFolderGroupState,
    #[error(transparent)]
    Database(#[from] rusqlite::Error),
}

/// Persistent store for user settings and metadata.
///
/// Tables: user_preferences, folder_locks, pinned_folders, folder_covers,
/// organizer_rules, organizer_operations and organizer_conflicts.
/// Uses the same dual writer/reader + WAL pattern as `ThumbnailDiskCache`.
pub struct AppStateDb {
    writer: Arc<Mutex<Connection>>,
    reader: Arc<Mutex<Connection>>,
    #[allow(dead_code)]
    state_dir: PathBuf,
    /// True when the active writer connection is the primary on-disk database.
    /// False when running from a temp/in-memory fallback, in which case the
    /// legacy migration must not touch the primary path.
    on_primary_path: bool,
}

impl AppStateDb {
    #[cfg(test)]
    pub(crate) fn test_hold_writer(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.writer.lock().unwrap()
    }
    const ACL_HARDENED_MARKER: &'static str = ".acl_hardened";

    fn acl_marker_path(state_dir: &Path) -> PathBuf {
        state_dir.join(Self::ACL_HARDENED_MARKER)
    }

    /// Creates a new app state database at the specified directory.
    pub fn new(state_dir: PathBuf) -> rusqlite::Result<Self> {
        if let Err(e) = fs::create_dir_all(&state_dir) {
            log::warn!(
                "[APP-STATE] Failed to ensure state directory {:?}: {}",
                state_dir,
                e
            );
        }

        // PERF: Skip ACL hardening if marker file exists (same pattern as ThumbnailDiskCache).
        // SetNamedSecurityInfoW is an LSASS round-trip that costs ~30-80ms on cold start.
        let primary_hardened = if Self::acl_marker_path(&state_dir).exists() {
            true
        } else {
            let hardened = db_utils::harden_directory_permissions(&state_dir);
            if hardened {
                let _ = fs::write(Self::acl_marker_path(&state_dir), b"1");
            }
            if !hardened {
                log::warn!(
                    "[APP-STATE] State directory ACL hardening failed for {:?}",
                    state_dir
                );
            }
            hardened
        };

        let db_path = state_dir.join("app_state.db");
        let temp_fallback_path = std::env::temp_dir()
            .join("MTT-File-Manager")
            .join("app_state_fallback.db");

        // 1. Open WRITER connection (Primary -> Temp fallback -> Memory fallback)
        let (writer_conn, active_db_path) = if primary_hardened {
            match Connection::open(&db_path) {
                Ok(c) => (c, Some(db_path.clone())),
                Err(primary_err) => {
                    log::warn!(
                        "[APP-STATE] Failed to open database at {:?}: {:?}",
                        db_path,
                        primary_err
                    );
                    let (conn, fallback_path) =
                        db_utils::open_temp_fallback_connection(&temp_fallback_path)?;
                    (conn, fallback_path)
                }
            }
        } else {
            log::warn!(
                "[APP-STATE] Skipping primary path due to ACL hardening failure at {:?}",
                state_dir
            );
            let (conn, fallback_path) =
                db_utils::open_temp_fallback_connection(&temp_fallback_path)?;
            (conn, fallback_path)
        };

        let on_primary_path = active_db_path.as_deref() == Some(db_path.as_path());

        db_utils::apply_default_pragmas(&writer_conn);

        // 2. Open READER connection
        let reader_conn = if let Some(path) = active_db_path.as_ref() {
            match Connection::open(path) {
                Ok(c) => Some(c),
                Err(e) => {
                    log::warn!(
                        "[APP-STATE] Failed to open reader connection at {:?}: {:?}. Sharing writer.",
                        path, e
                    );
                    None
                }
            }
        } else {
            None
        };

        // 3. Schema Migrations
        Self::run_migrations(&writer_conn)?;

        let writer = Arc::new(Mutex::new(writer_conn));
        let reader = if let Some(reader_conn) = reader_conn {
            db_utils::apply_default_pragmas(&reader_conn);
            Arc::new(Mutex::new(reader_conn))
        } else {
            writer.clone()
        };

        Ok(Self {
            writer,
            reader,
            state_dir,
            on_primary_path,
        })
    }

    /// Builds an in-memory app state database as a last-resort fallback.
    ///
    /// Used by the bootstrap when the primary constructor panics or cannot open
    /// any on-disk store. State is session-only and never persisted. This never
    /// touches the filesystem, so it does not repeat the deterministic failure
    /// that forced the fallback.
    pub fn new_in_memory() -> rusqlite::Result<Self> {
        let writer_conn = Connection::open_in_memory()?;
        db_utils::apply_default_pragmas(&writer_conn);
        Self::run_migrations(&writer_conn)?;

        let writer = Arc::new(Mutex::new(writer_conn));
        // A second in-memory connection would be a distinct empty database, so
        // the reader must share the writer connection here.
        let reader = writer.clone();

        Ok(Self {
            writer,
            reader,
            state_dir: std::env::temp_dir(),
            on_primary_path: false,
        })
    }

    /// Returns true when the active writer is the primary on-disk database.
    ///
    /// The legacy migration only runs when the active store is primary, so a
    /// fallback instance never rewrites the primary database file.
    pub fn is_on_primary_path(&self) -> bool {
        self.on_primary_path
    }

    fn run_migrations(conn: &Connection) -> rusqlite::Result<()> {
        saved_searches::create_table(conn)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS folder_column_widths (
            location TEXT NOT NULL,
            column_id TEXT NOT NULL,
            width REAL NOT NULL,
            PRIMARY KEY(location, column_id)
        ) WITHOUT ROWID;",
        )?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS user_preferences (
                key TEXT PRIMARY KEY,
                value TEXT
            )",
            [],
        )
        .unwrap_or(0);

        conn.execute(
            "CREATE TABLE IF NOT EXISTS folder_covers (
                folder_path TEXT PRIMARY KEY,
                cover_path TEXT
            )",
            [],
        )
        .unwrap_or(0);

        // Folder locks table (per-folder view preferences)
        // Migration: drop legacy table that had a search_query NOT NULL column,
        // which caused INSERT failures (constraint violation error 1299).
        let has_search_query_col = conn
            .prepare("SELECT search_query FROM folder_locks LIMIT 0")
            .is_ok();
        if has_search_query_col {
            conn.execute("DROP TABLE folder_locks", []).unwrap_or(0);
        }
        conn.execute(
            "CREATE TABLE IF NOT EXISTS folder_locks (
                path TEXT PRIMARY KEY,
                view_mode TEXT NOT NULL,
                sort_mode TEXT NOT NULL,
                sort_descending TEXT NOT NULL,
                folders_position TEXT NOT NULL,
                group_mode TEXT NOT NULL DEFAULT 'none',
                group_descending TEXT NOT NULL DEFAULT 'false',
                scope TEXT NOT NULL DEFAULT 'current_folder',
                grid_layout TEXT
            )",
            [],
        )
        .unwrap_or(0);
        let has_scope_col = conn
            .prepare("SELECT scope FROM folder_locks LIMIT 0")
            .is_ok();
        if !has_scope_col {
            conn.execute(
                "ALTER TABLE folder_locks
                 ADD COLUMN scope TEXT NOT NULL DEFAULT 'current_folder'",
                [],
            )
            .unwrap_or(0);
        }
        for (column, definition) in [
            ("group_mode", "TEXT NOT NULL DEFAULT 'none'"),
            ("group_descending", "TEXT NOT NULL DEFAULT 'false'"),
            ("grid_layout", "TEXT"),
        ] {
            let exists = conn
                .prepare(&format!("SELECT {column} FROM folder_locks LIMIT 0"))
                .is_ok();
            if !exists {
                conn.execute(
                    &format!("ALTER TABLE folder_locks ADD COLUMN {column} {definition}"),
                    [],
                )
                .unwrap_or(0);
            }
        }

        // A tree lock stays in folder_locks until the root is edited separately.
        conn.execute(
            "CREATE TABLE IF NOT EXISTS subfolder_locks (
                path TEXT PRIMARY KEY,
                view_mode TEXT NOT NULL,
                sort_mode TEXT NOT NULL,
                sort_descending TEXT NOT NULL,
                folders_position TEXT NOT NULL,
                group_mode TEXT NOT NULL,
                group_descending TEXT NOT NULL,
                grid_layout TEXT
            )",
            [],
        )?;

        // Quick Access pinned folders table
        conn.execute(
            "CREATE TABLE IF NOT EXISTS pinned_folders (
                path TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                position INTEGER NOT NULL DEFAULT 0
            )",
            [],
        )
        .unwrap_or(0);

        Self::migrate_folder_group_workspace_state(conn)?;

        Self::migrate_quick_access_order(conn)?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS file_tags (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL COLLATE NOCASE UNIQUE,
                color TEXT NOT NULL,
                position INTEGER NOT NULL DEFAULT 0,
                parent_id INTEGER
            )",
            [],
        )
        .unwrap_or(0);

        // Hierarchy migration: parent links were added after the first release.
        // Validity of parent_id (existing tag, no cycles) is enforced in the
        // operations layer, not by a foreign key, so subtree deletion can
        // remove parents and children in one transaction without FK ordering.
        if conn
            .prepare("SELECT parent_id FROM file_tags LIMIT 0")
            .is_err()
        {
            conn.execute("ALTER TABLE file_tags ADD COLUMN parent_id INTEGER", [])
                .unwrap_or(0);
        }

        conn.execute(
            "CREATE TABLE IF NOT EXISTS file_tag_assignments (
                file_path TEXT NOT NULL COLLATE NOCASE,
                tag_id INTEGER NOT NULL,
                PRIMARY KEY (file_path, tag_id),
                FOREIGN KEY (tag_id) REFERENCES file_tags(id) ON DELETE CASCADE
            )",
            [],
        )
        .unwrap_or(0);

        Self::migrate_file_tag_assignments_to_nocase(conn);

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_file_tag_assignments_tag
             ON file_tag_assignments(tag_id)",
            [],
        )
        .unwrap_or(0);

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_file_tag_assignments_tag_path
             ON file_tag_assignments(tag_id, file_path)",
            [],
        )
        .unwrap_or(0);

        // File entry cache (persistent metadata for tag views).
        // Used to skip GetFileAttributesExW syscalls on tag selection,
        // especially on a cold NTFS cache after restart or long idle.
        conn.execute(
            "CREATE TABLE IF NOT EXISTS file_entry_cache (
                file_path TEXT PRIMARY KEY COLLATE NOCASE,
                is_dir INTEGER NOT NULL,
                size INTEGER NOT NULL,
                modified INTEGER NOT NULL,
                created INTEGER,
                is_hidden INTEGER NOT NULL,
                sync_status INTEGER NOT NULL,
                cached_at INTEGER NOT NULL
            )",
            [],
        )
        .unwrap_or(0);

        conn.execute(
            "CREATE TABLE IF NOT EXISTS organizer_rules (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 source_folder TEXT NOT NULL COLLATE NOCASE,
                 destination_folder TEXT NOT NULL COLLATE NOCASE,
                 extensions TEXT NOT NULL,
                 enabled INTEGER NOT NULL DEFAULT 1,
                 conflict_policy TEXT NOT NULL DEFAULT 'ask',
                 conflict_folder TEXT COLLATE NOCASE
             )",
            [],
        )
        .unwrap_or(0);

        for (column, definition) in [
            ("conflict_policy", "TEXT NOT NULL DEFAULT 'ask'"),
            ("conflict_folder", "TEXT COLLATE NOCASE"),
        ] {
            if conn
                .prepare(&format!("SELECT {column} FROM organizer_rules LIMIT 0"))
                .is_err()
            {
                conn.execute(
                    &format!("ALTER TABLE organizer_rules ADD COLUMN {column} {definition}"),
                    [],
                )?;
            }
        }

        organizer_pause::migrate_individual_pauses(conn)?;
        organizer_operation_schema::migrate(conn)?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS organizer_conflicts (
                conflict_id TEXT PRIMARY KEY NOT NULL
                    CHECK(CAST(conflict_id AS INTEGER) > 0
                          AND printf('%lld', CAST(conflict_id AS INTEGER)) = conflict_id),
                operation_id TEXT NOT NULL UNIQUE,
                rule_id INTEGER NOT NULL,
                source_path TEXT NOT NULL COLLATE NOCASE,
                destination_path TEXT NOT NULL COLLATE NOCASE,
                source_path_bytes BLOB,
                destination_path_bytes BLOB,
                source_snapshot BLOB NOT NULL,
                destination_snapshot BLOB,
                created_at INTEGER NOT NULL,
                last_checked_at INTEGER NOT NULL,
                status TEXT NOT NULL CHECK(status IN ('pending', 'resolved', 'obsolete', 'cancelled')),
                FOREIGN KEY (operation_id) REFERENCES organizer_operations(operation_id)
            )",
            [],
        )?;

        for column in ["source_path_bytes", "destination_path_bytes"] {
            if conn
                .prepare(&format!("SELECT {column} FROM organizer_conflicts LIMIT 0"))
                .is_err()
            {
                conn.execute(
                    &format!("ALTER TABLE organizer_conflicts ADD COLUMN {column} BLOB"),
                    [],
                )?;
            }
        }
        backfill_organizer_path_blobs(conn, "organizer_conflicts", "conflict_id")?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS organizer_conflict_sequence (
                singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                next_id INTEGER NOT NULL CHECK(next_id > 0)
            )",
            [],
        )?;

        conn.execute(
            "INSERT OR IGNORE INTO organizer_conflict_sequence (singleton, next_id)
             SELECT 1, COALESCE(MAX(CAST(conflict_id AS INTEGER)), 0) + 1
             FROM organizer_conflicts",
            [],
        )?;

        conn.execute_batch(
            "CREATE TRIGGER IF NOT EXISTS validate_organizer_conflict_insert
             BEFORE INSERT ON organizer_conflicts
             WHEN NEW.conflict_id IS NULL
                  OR CAST(NEW.conflict_id AS INTEGER) <= 0
                  OR printf('%lld', CAST(NEW.conflict_id AS INTEGER)) <> NEW.conflict_id
                  OR NEW.status NOT IN ('pending', 'resolved', 'obsolete', 'cancelled')
             BEGIN
                 SELECT RAISE(ABORT, 'invalid organizer conflict');
             END;
             CREATE TRIGGER IF NOT EXISTS validate_organizer_conflict_update
             BEFORE UPDATE ON organizer_conflicts
             WHEN NEW.conflict_id IS NULL
                  OR CAST(NEW.conflict_id AS INTEGER) <= 0
                  OR printf('%lld', CAST(NEW.conflict_id AS INTEGER)) <> NEW.conflict_id
                  OR NEW.status NOT IN ('pending', 'resolved', 'obsolete', 'cancelled')
             BEGIN
                 SELECT RAISE(ABORT, 'invalid organizer conflict');
             END;",
        )?;

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_organizer_conflicts_created_at
             ON organizer_conflicts(created_at DESC)",
            [],
        )?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS organizer_conflict_resolutions (
                conflict_id TEXT PRIMARY KEY NOT NULL,
                rename_source INTEGER NOT NULL CHECK(rename_source IN (0, 1)),
                target_path TEXT NOT NULL COLLATE NOCASE,
                target_path_bytes BLOB NOT NULL,
                expected_snapshot BLOB NOT NULL,
                owner_id TEXT NOT NULL,
                started_at INTEGER NOT NULL,
                FOREIGN KEY (conflict_id) REFERENCES organizer_conflicts(conflict_id)
                    ON DELETE CASCADE
            )",
            [],
        )?;
        if conn
            .prepare("SELECT expected_snapshot FROM organizer_conflict_resolutions LIMIT 0")
            .is_err()
        {
            conn.execute(
                "ALTER TABLE organizer_conflict_resolutions ADD COLUMN expected_snapshot BLOB",
                [],
            )?;
            conn.execute(
                "UPDATE organizer_conflict_resolutions
                 SET expected_snapshot = (
                     SELECT CASE WHEN organizer_conflict_resolutions.rename_source = 1
                                 THEN c.source_snapshot ELSE c.destination_snapshot END
                     FROM organizer_conflicts c
                     WHERE c.conflict_id = organizer_conflict_resolutions.conflict_id
                 )",
                [],
            )?;
        }
        if conn
            .prepare("SELECT owner_id FROM organizer_conflict_resolutions LIMIT 0")
            .is_err()
        {
            conn.execute(
                "ALTER TABLE organizer_conflict_resolutions ADD COLUMN owner_id TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }

        file_tags::seed_default_file_tags(conn);
        auto_tag_rules::create_auto_tag_rules_table(conn);
        Ok(())
    }

    fn migrate_folder_group_workspace_state(conn: &Connection) -> rusqlite::Result<()> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS folder_groups (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL COLLATE NOCASE UNIQUE,
                position INTEGER NOT NULL DEFAULT 0,
                tabs_json TEXT
            );
            CREATE TABLE IF NOT EXISTS folder_group_paths (
                group_id INTEGER NOT NULL,
                path TEXT NOT NULL,
                position INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (group_id, position)
            );",
        )?;

        // Older groups only stored outer tab paths, so leave their new state
        // null and let the loader continue opening them as mono-panel tabs.
        if conn
            .prepare("SELECT tabs_json FROM folder_groups LIMIT 0")
            .is_err()
        {
            conn.execute("ALTER TABLE folder_groups ADD COLUMN tabs_json TEXT", [])?;
        }
        Ok(())
    }

    fn migrate_quick_access_order(conn: &Connection) -> rusqlite::Result<()> {
        let transaction =
            rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let initialized: bool = transaction.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM user_preferences WHERE key = 'quick_access_order_v1'
             )",
            [],
            |row| row.get(0),
        )?;
        if initialized {
            return transaction.commit();
        }

        let pinned_paths = {
            let mut statement =
                transaction.prepare("SELECT path FROM pinned_folders ORDER BY position, path")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let group_ids = {
            let mut statement =
                transaction.prepare("SELECT id FROM folder_groups ORDER BY position, id")?;
            let rows = statement.query_map([], |row| row.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        for (position, path) in pinned_paths.iter().enumerate() {
            transaction.execute(
                "UPDATE pinned_folders SET position = ? WHERE path = ?",
                rusqlite::params![position as i64, path],
            )?;
        }
        let group_offset = pinned_paths.len() as i64;
        for (position, group_id) in group_ids.iter().enumerate() {
            transaction.execute(
                "UPDATE folder_groups SET position = ? WHERE id = ?",
                rusqlite::params![group_offset + position as i64, group_id],
            )?;
        }
        transaction.execute(
            "INSERT INTO user_preferences (key, value)
             VALUES ('quick_access_order_v1', 'true')",
            [],
        )?;
        transaction.commit()
    }

    fn migrate_file_tag_assignments_to_nocase(conn: &Connection) {
        let create_sql = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'file_tag_assignments'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap_or_default();

        if create_sql
            .to_ascii_uppercase()
            .contains("FILE_PATH TEXT NOT NULL COLLATE NOCASE")
        {
            return;
        }

        let migration = (|| -> rusqlite::Result<usize> {
            let tx = conn.unchecked_transaction()?;
            tx.execute(
                "ALTER TABLE file_tag_assignments RENAME TO file_tag_assignments_old",
                [],
            )?;
            tx.execute(
                "CREATE TABLE file_tag_assignments (
                    file_path TEXT NOT NULL COLLATE NOCASE,
                    tag_id INTEGER NOT NULL,
                    PRIMARY KEY (file_path, tag_id),
                    FOREIGN KEY (tag_id) REFERENCES file_tags(id) ON DELETE CASCADE
                )",
                [],
            )?;

            let rows_to_insert = {
                let mut stmt = tx.prepare(
                    "SELECT replace(file_path, '/', '\\'), tag_id
                     FROM file_tag_assignments_old
                     ORDER BY rowid ASC",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })?;

                let mut canonical_by_key = std::collections::HashMap::<String, String>::new();
                let mut rows_to_insert = Vec::new();
                for row in rows {
                    let (path, tag_id) = row?;
                    let key = path.to_lowercase();
                    let canonical_path = canonical_by_key
                        .entry(key)
                        .or_insert_with(|| path.clone())
                        .clone();
                    rows_to_insert.push((canonical_path, tag_id));
                }
                rows_to_insert
            };

            let mut inserted = 0usize;
            {
                let mut insert_stmt = tx.prepare(
                    "INSERT OR IGNORE INTO file_tag_assignments (file_path, tag_id)
                     VALUES (?1, ?2)",
                )?;
                for (path, tag_id) in rows_to_insert {
                    inserted += insert_stmt.execute(params![path, tag_id])?;
                }
            }

            tx.execute("DROP TABLE file_tag_assignments_old", [])?;
            tx.commit()?;
            Ok(inserted)
        })();

        match migration {
            Ok(inserted) => log::info!(
                "[APP-STATE] Migrated file_tag_assignments to NOCASE path keys ({} rows)",
                inserted
            ),
            Err(error) => log::error!(
                "[APP-STATE] Failed to migrate file_tag_assignments to NOCASE path keys: {:?}",
                error
            ),
        }
    }
}

fn backfill_organizer_path_blobs(
    conn: &Connection,
    table: &str,
    id_column: &str,
) -> rusqlite::Result<()> {
    let rows = {
        let mut statement = conn.prepare(&format!(
            "SELECT {id_column}, source_path, destination_path FROM {table}
             WHERE source_path_bytes IS NULL OR destination_path_bytes IS NULL"
        ))?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (id, source, destination) in rows {
        conn.execute(
            &format!(
                "UPDATE {table} SET source_path_bytes = ?1, destination_path_bytes = ?2
                 WHERE {id_column} = ?3"
            ),
            params![
                organizer_operations::path_bytes(Path::new(&source)),
                organizer_operations::path_bytes(Path::new(&destination)),
                id,
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod fallback_tests {
    use super::*;

    #[test]
    fn new_in_memory_is_not_primary_and_is_read_write() {
        let db = AppStateDb::new_in_memory().expect("in-memory app state db must build");
        assert!(
            !db.is_on_primary_path(),
            "in-memory fallback must never report the primary path"
        );

        db.set_preference("fallback_probe", "ok")
            .expect("in-memory fallback must be writable");
        assert_eq!(db.get_preference("fallback_probe").as_deref(), Some("ok"));
    }

    #[test]
    fn quick_access_order_migration_preserves_legacy_order_once() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE user_preferences (key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE pinned_folders (
                 path TEXT PRIMARY KEY,
                 display_name TEXT NOT NULL,
                 position INTEGER NOT NULL
             );
             CREATE TABLE folder_groups (
                 id INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 position INTEGER NOT NULL
             );
             INSERT INTO pinned_folders VALUES ('folder-a', 'A', 2);
             INSERT INTO pinned_folders VALUES ('folder-b', 'B', 8);
             INSERT INTO folder_groups VALUES (1, 'Group A', 0);
             INSERT INTO folder_groups VALUES (2, 'Group B', 4);",
        )
        .unwrap();

        AppStateDb::migrate_quick_access_order(&conn).unwrap();
        let pinned_positions: Vec<i64> = {
            let mut statement = conn
                .prepare("SELECT position FROM pinned_folders ORDER BY position")
                .unwrap();
            let rows = statement.query_map([], |row| row.get(0)).unwrap();
            rows.collect::<rusqlite::Result<_>>().unwrap()
        };
        let group_positions: Vec<i64> = {
            let mut statement = conn
                .prepare("SELECT position FROM folder_groups ORDER BY position")
                .unwrap();
            let rows = statement.query_map([], |row| row.get(0)).unwrap();
            rows.collect::<rusqlite::Result<_>>().unwrap()
        };
        assert_eq!(pinned_positions, [0, 1]);
        assert_eq!(group_positions, [2, 3]);

        conn.execute("UPDATE folder_groups SET position = 0 WHERE id = 1", [])
            .unwrap();
        AppStateDb::migrate_quick_access_order(&conn).unwrap();
        let interleaved_group_position: i64 = conn
            .query_row(
                "SELECT position FROM folder_groups WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(interleaved_group_position, 0);
    }

    #[test]
    fn folder_group_workspace_migration_preserves_legacy_paths() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE folder_groups (
                 id INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 position INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE folder_group_paths (
                 group_id INTEGER NOT NULL,
                 path TEXT NOT NULL,
                 position INTEGER NOT NULL DEFAULT 0,
                 PRIMARY KEY (group_id, position)
             );
             INSERT INTO folder_groups VALUES (1, 'Legacy', 0);
             INSERT INTO folder_group_paths VALUES (1, 'folder-a', 0);",
        )
        .unwrap();

        AppStateDb::migrate_folder_group_workspace_state(&conn).unwrap();
        AppStateDb::migrate_folder_group_workspace_state(&conn).unwrap();

        let tabs_json: Option<String> = conn
            .query_row(
                "SELECT tabs_json FROM folder_groups WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let path: String = conn
            .query_row(
                "SELECT path FROM folder_group_paths WHERE group_id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tabs_json, None);
        assert_eq!(path, "folder-a");
    }
}
