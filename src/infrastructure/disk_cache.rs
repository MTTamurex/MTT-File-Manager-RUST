//! Persistent SQLite cache for thumbnails and folder previews.
//!
//! Connection management, ACL hardening, and PRAGMA setup are delegated to
//! `crate::infrastructure::db_utils`.

use parking_lot::Mutex;
use rusqlite::Connection;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crate::domain::thumbnail::MAX_THUMBNAIL_SIDE;

use super::db_utils;

mod cleanup;
mod clear;
pub use clear::ClearOutcome;
mod folder_previews;
pub use folder_previews::{FolderPreviewPixels, FolderPreviewSource};
#[cfg(test)]
mod compatibility_tests;
mod cover_changes;
pub(crate) use cover_changes::ThumbnailExtraction;
mod gc;
pub(crate) mod media_dimensions;
mod sizes;
mod thumbnail_freshness;
pub(crate) use thumbnail_freshness::ThumbnailSource;
mod thumbnails_repo;
mod write_gate;
pub(crate) use write_gate::is_busy_write_error;

// Bumped 3 -> 4: composed previews are now stored as lossy WebP (q90) instead of
// lossless — several times faster to decode on the warm path. Old lossless rows
// are invalidated by the version mismatch and recomposed once.
const FOLDER_PREVIEW_CACHE_FORMAT_VERSION: i64 = 4;
/// Lossy quality for stored folder previews. Alpha is still compressed
/// losslessly by libwebp (alpha_quality=100), so transparency is exact; only the
/// RGB channels see q90 loss, which is imperceptible at grid display sizes.
pub(crate) const FOLDER_PREVIEW_WEBP_QUALITY: f32 = 90.0;
const ACL_HARDENED_MARKER: &str = ".acl_hardened_v1";
const LEGACY_CLEANUP_MARKER: &str = ".legacy_cleanup_v1";
const OVERSIZED_CLEANUP_MARKER: &str = ".oversized_cleanup_v1";

/// Allowed table targets for batch-delete operations.
/// Using an enum instead of raw &str prevents SQL injection through
/// table or column names.
#[derive(Clone, Copy)]
enum CacheTable {
    Thumbnails,
    FolderPreviews,
    FolderPreviewVariants,
}

impl CacheTable {
    fn table_name(self) -> &'static str {
        match self {
            Self::Thumbnails => "thumbnails",
            Self::FolderPreviews => "folder_previews",
            Self::FolderPreviewVariants => "folder_preview_variants",
        }
    }
    fn key_col(self) -> &'static str {
        match self {
            Self::Thumbnails => "id",
            Self::FolderPreviews | Self::FolderPreviewVariants => "folder_path",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ThumbnailCacheEntry {
    pub data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub requested_size: u32,
    /// The `modified_at` epoch stored in the DB row.  Used by callers to
    /// detect stale fallback results from `get_latest`.
    pub modified_at: u64,
}

impl ThumbnailCacheEntry {
    /// Returns true when this cached entry can satisfy a request for `req_size`.
    pub fn satisfies_request(&self, req_size: u32) -> bool {
        let cached_max_dim = self.width.max(self.height);
        if cached_max_dim == 0 {
            return false;
        }

        if cached_max_dim > MAX_THUMBNAIL_SIDE || self.requested_size > MAX_THUMBNAIL_SIDE {
            return false;
        }

        let req_size = req_size.min(MAX_THUMBNAIL_SIDE);
        cached_max_dim >= req_size || self.requested_size >= req_size
    }
}

/// Manages persistent thumbnail storage in SQLite
pub struct ThumbnailDiskCache {
    writer: Arc<Mutex<Connection>>, // For put, set_*, garbage_collect (DELETE)
    reader: Arc<Mutex<Connection>>, // For get, get_*, check existence
    cache_dir: PathBuf,
    /// True when the active writer connection is the primary on-disk database.
    /// False for a temp/in-memory fallback.
    on_primary_path: bool,
    /// On-disk file the writer uses (primary or temp fallback); None in memory.
    active_db_path: Option<PathBuf>,
    cover_changes: Mutex<cover_changes::CoverChanges>,
}

impl ThumbnailDiskCache {
    /// Creates a new disk cache at the specified directory
    pub fn new(cache_dir: PathBuf) -> rusqlite::Result<Self> {
        let startup_start = Instant::now();
        let mut last_step = startup_start;
        macro_rules! log_step {
            ($label:literal) => {{
                let now = Instant::now();
                log::info!(
                    "[STARTUP] thumbnail_disk_cache {} step_ms={} total_ms={}",
                    $label,
                    now.duration_since(last_step).as_millis(),
                    now.duration_since(startup_start).as_millis()
                );
                last_step = now;
            }};
        }

        // Ensure directory exists
        if let Err(e) = fs::create_dir_all(&cache_dir) {
            log::warn!(
                "[DISK-CACHE] Failed to ensure cache directory {:?}: {}",
                cache_dir,
                e
            );
        }
        log_step!("ensure_dir");

        // Harden directory permissions once per cache directory: restrict to owner
        // to prevent cache poisoning by other local users without paying the
        // SetNamedSecurityInfoW cost on every startup.
        let primary_hardened = Self::harden_permissions_once(&cache_dir);
        if !primary_hardened {
            log::warn!(
                "[DISK-CACHE] Primary cache directory ACL hardening failed for {:?}",
                cache_dir
            );
        }
        log_step!("acl_harden_once");

        // Clean up legacy files if they exist (Migration)
        Self::cleanup_legacy_once(&cache_dir);
        log_step!("legacy_cleanup_once");

        let db_path = cache_dir.join("thumbnails.db");
        let temp_fallback_path = std::env::temp_dir()
            .join("MTT-File-Manager")
            .join("thumbnails_fallback.db");

        // 1. Open WRITER connection (Primary -> Temp fallback -> Memory fallback)
        let (writer_conn, active_db_path) = if primary_hardened {
            match Connection::open(&db_path) {
                Ok(c) => (c, Some(db_path.clone())),
                Err(primary_err) => {
                    log::warn!(
                        "[Cache] Failed to open database at {:?}: {:?}",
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
                "[Cache] Skipping primary database path due to ACL hardening failure at {:?}",
                cache_dir
            );
            let (conn, fallback_path) =
                db_utils::open_temp_fallback_connection(&temp_fallback_path)?;
            (conn, fallback_path)
        };
        log_step!("open_writer");

        let on_primary_path = active_db_path.as_deref() == Some(db_path.as_path());

        // Performance Tuning: Use WAL mode for better concurrency (readers don't block writers)
        // and NORMAL synchronous for faster writes (safe in WAL mode).
        db_utils::apply_default_pragmas(&writer_conn);
        log_step!("writer_pragmas");

        // 2. Open READER connection (Secondary)
        // In WAL mode, this can read while writer is busy. If reader cannot be opened,
        // we safely share the writer connection.
        let reader_conn = if let Some(path) = active_db_path.as_ref() {
            match Connection::open(path) {
                Ok(c) => Some(c),
                Err(e) => {
                    log::warn!(
                        "[Cache] Failed to open reader connection at {:?}: {:?}. Falling back to shared writer connection.",
                        path, e
                    );
                    None
                }
            }
        } else {
            // Writer is in-memory fallback: share writer connection to keep consistency.
            None
        };
        log_step!("open_reader");

        // 3. Schema Migrations (Run on Writer)
        Self::run_migrations(&writer_conn, &cache_dir);
        log_step!("migrations");
        // Migrations above may wait the default 5 s. Later writes are only
        // cache: one that finds the file held by another app window (a clear
        // there) gives up quickly instead of holding the shared writer, which
        // UI removals also need.
        if let Err(error) = writer_conn.busy_timeout(write_gate::BRIEF_WAIT) {
            log::warn!(
                "[Cache] Could not shorten the writer busy timeout: {:?}",
                error
            );
        }

        let writer = Arc::new(Mutex::new(writer_conn));
        let reader = if let Some(reader_conn) = reader_conn {
            db_utils::apply_default_pragmas(&reader_conn);
            log_step!("reader_pragmas");
            Arc::new(Mutex::new(reader_conn))
        } else {
            // SAFETY INVARIANT: when reader == writer (same Arc), no code path
            // may hold the writer lock and then call a method that acquires the
            // reader lock (or vice-versa), because the mutex is NOT reentrant
            // and will deadlock.  This fallback only activates for
            // in-memory databases where opening a second connection is impossible.
            log::warn!(
                "[Cache] Reader shares writer connection — nested lock calls will deadlock."
            );
            writer.clone()
        };
        let _ = last_step;

        Ok(Self {
            writer,
            reader,
            cache_dir,
            on_primary_path,
            active_db_path,
            cover_changes: Default::default(),
        })
    }

    /// Builds an in-memory thumbnail cache as a last-resort fallback.
    ///
    /// Used by the bootstrap when the primary constructor panics or cannot open
    /// any on-disk store. Thumbnails are session-only and never persisted. This
    /// never touches the filesystem, so it does not repeat the deterministic
    /// failure that forced the fallback.
    pub fn new_in_memory() -> rusqlite::Result<Self> {
        let writer_conn = Connection::open_in_memory()?;
        db_utils::apply_default_pragmas(&writer_conn);
        let cache_dir = std::env::temp_dir();
        Self::run_migrations(&writer_conn, &cache_dir);

        let writer = Arc::new(Mutex::new(writer_conn));
        // A second in-memory connection would be a distinct empty database, so
        // the reader must share the writer connection here.
        let reader = writer.clone();

        Ok(Self {
            writer,
            reader,
            cache_dir,
            on_primary_path: false,
            active_db_path: None,
            cover_changes: Default::default(),
        })
    }

    /// Returns true when the active writer is the primary on-disk database.
    pub fn is_on_primary_path(&self) -> bool {
        self.on_primary_path
    }

    /// Stable primary database path, also used by legacy settings migration.
    pub(crate) fn primary_database_path(&self) -> PathBuf {
        self.cache_dir.join("thumbnails.db")
    }

    fn marker_path(cache_dir: &Path, marker_name: &str) -> PathBuf {
        cache_dir.join(marker_name)
    }

    fn write_marker(cache_dir: &Path, marker_name: &str) {
        let marker_path = Self::marker_path(cache_dir, marker_name);
        if let Err(error) = fs::write(&marker_path, b"ok") {
            log::debug!(
                "[DISK-CACHE] Failed to write marker {:?}: {}",
                marker_path,
                error
            );
        }
    }

    fn harden_permissions_once(cache_dir: &Path) -> bool {
        let marker_path = Self::marker_path(cache_dir, ACL_HARDENED_MARKER);
        if marker_path.exists() {
            return true;
        }

        let hardened = db_utils::harden_directory_permissions(cache_dir);
        if hardened {
            Self::write_marker(cache_dir, ACL_HARDENED_MARKER);
        }
        hardened
    }

    fn cleanup_legacy_once(cache_dir: &Path) {
        let marker_path = Self::marker_path(cache_dir, LEGACY_CLEANUP_MARKER);
        if marker_path.exists() {
            return;
        }

        Self::cleanup_legacy(cache_dir);
        Self::write_marker(cache_dir, LEGACY_CLEANUP_MARKER);
    }

    fn cleanup_oversized_thumbnails_once(conn: &Connection, cache_dir: &Path) {
        let marker_path = Self::marker_path(cache_dir, OVERSIZED_CLEANUP_MARKER);
        if marker_path.exists() {
            return;
        }

        // Enforce the thumbnail cache contract once. Running this on every
        // startup can scan a large thumbnails table before the window appears.
        conn.execute(
            "DELETE FROM thumbnails
             WHERE width > ? OR height > ? OR requested_size > ?",
            [
                MAX_THUMBNAIL_SIDE as i64,
                MAX_THUMBNAIL_SIDE as i64,
                MAX_THUMBNAIL_SIDE as i64,
            ],
        )
        .unwrap_or_else(|e| {
            log::warn!("[Cache] Failed to remove oversized thumbnails: {:?}", e);
            0
        });
        Self::write_marker(cache_dir, OVERSIZED_CLEANUP_MARKER);
    }

    fn run_migrations(conn: &Connection, cache_dir: &Path) {
        media_dimensions::create_table(conn);
        // Create table (with path for GC)
        conn.execute(
            "CREATE TABLE IF NOT EXISTS thumbnails (
                id TEXT PRIMARY KEY,
                path TEXT,
                data BLOB,
                modified_at INTEGER,
                created_at INTEGER,
                width INTEGER DEFAULT 0,
                height INTEGER DEFAULT 0
            )",
            [],
        )
        .unwrap_or_else(|e| {
            log::warn!("[Cache] Failed to create thumbnails table: {:?}", e);
            0
        });

        // Migration: Add path column if missing
        let _ = conn.execute("ALTER TABLE thumbnails ADD COLUMN path TEXT", []);

        // Migration: Add width and height columns if missing
        let _ = conn.execute(
            "ALTER TABLE thumbnails ADD COLUMN width INTEGER DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE thumbnails ADD COLUMN height INTEGER DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE thumbnails ADD COLUMN requested_size INTEGER DEFAULT 0",
            [],
        );
        let _ = conn.execute("ALTER TABLE thumbnails ADD COLUMN modified_nanos TEXT", []);
        let _ = conn.execute("ALTER TABLE thumbnails ADD COLUMN source_size INTEGER", []);
        let _ = conn.execute(
            "ALTER TABLE thumbnails ADD COLUMN source_created_nanos TEXT",
            [],
        );

        Self::cleanup_oversized_thumbnails_once(conn, cache_dir);

        // OPTIMIZATION: Index on path to speed up directory clearing
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_thumbnails_path ON thumbnails(path)",
            [],
        )
        .unwrap_or(0);

        // Folder preview cache table (Shell sandwich icons)
        conn.execute(
            "CREATE TABLE IF NOT EXISTS folder_previews (
                folder_path TEXT PRIMARY KEY,
                data BLOB NOT NULL,
                width INTEGER NOT NULL,
                height INTEGER NOT NULL,
                bucket_size INTEGER NOT NULL DEFAULT 256,
                format_version INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL
            )",
            [],
        )
        .unwrap_or(0);

        let _ = conn.execute(
            "ALTER TABLE folder_previews ADD COLUMN bucket_size INTEGER NOT NULL DEFAULT 256",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE folder_previews ADD COLUMN format_version INTEGER NOT NULL DEFAULT 0",
            [],
        );

        folder_previews::initialize_variant_table(conn);

        // Legacy shell icon cache. Shell namespace, drive, special folder, and
        // shared extension icons must follow the current Windows Shell state;
        // only unique per-file icons are persisted in `file_icons.db`.
        conn.execute("DROP TABLE IF EXISTS shell_icons", [])
            .unwrap_or(0);
    }

    /// Migration utility: removes old folder-based cache
    fn cleanup_legacy(cache_dir: &Path) {
        if let Ok(entries) = fs::read_dir(cache_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    // Our legacy dirs were 2-char hex prefixes (aa, ab, 01...)
                    if name.len() == 2 && name.chars().all(|c| c.is_ascii_hexdigit()) {
                        let _ = fs::remove_dir_all(path);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod fallback_tests {
    use super::*;
    use std::time::SystemTime;

    #[test]
    fn new_in_memory_is_not_primary_and_schema_is_usable() {
        let cache =
            ThumbnailDiskCache::new_in_memory().expect("in-memory thumbnail cache must build");
        assert!(
            !cache.is_on_primary_path(),
            "in-memory fallback must never report the primary path"
        );

        // Querying an absent path exercises the reader connection and schema
        // without panicking; a fresh cache returns no entry.
        assert!(cache
            .get(Path::new("C:/does/not/exist.png"), SystemTime::UNIX_EPOCH)
            .is_none());
    }
}
