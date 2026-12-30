//! Original media dimensions, independent of thumbnail sizes and preview settings.
use super::ThumbnailDiskCache;
use crate::domain::file_entry::FileVersion;
use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use rusqlite::{params, Connection};
use std::{path::Path, sync::Arc, time::Duration};

const MAX_ROWS: i64 = 524_288;
const WRITE_BATCH: usize = 128;

pub(super) fn create_table(db: &Connection) {
    if db
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS media_dimensions (
                id TEXT PRIMARY KEY,
                size INTEGER NOT NULL, modified INTEGER NOT NULL, created INTEGER,
                width INTEGER NOT NULL, height INTEGER NOT NULL
            )",
        )
        .is_err()
    {
        log::warn!("Original dimensions will only be cached in memory");
    }
}

pub(crate) struct Key {
    id: String,
    version: FileVersion,
}

impl Key {
    pub(crate) fn new(path: &Path, version: FileVersion) -> Option<Self> {
        // A failed stat or a synthetic listing must never become a persistent hit.
        (version.modified != 0
            && version.modified <= i64::MAX as u64
            && version
                .created
                .is_none_or(|created| created <= i64::MAX as u64)
            && version.size != 0
            && version.size <= i64::MAX as u64)
            .then(|| Self {
                id: ThumbnailDiskCache::hash_path(path),
                version,
            })
    }
}

enum Change {
    Save(Key, [u32; 2]),
    Forget(String),
}

enum Command {
    Read(Vec<Key>, Sender<Vec<Option<[u32; 2]>>>),
    Change(Change),
    Shutdown(Sender<()>),
}

/// Queue invalidations in the same order as writes. Only column workers wait
/// for lookups; watcher events and the UI never wait for SQLite or a clear.
pub(crate) struct Store(Sender<Command>);

impl Store {
    pub(crate) fn start(cache: Arc<ThumbnailDiskCache>) -> Option<Self> {
        let (sender, receiver) = unbounded();
        crate::spawn_named("dimension-cache", move || {
            if process(&cache, receiver).is_err() {
                log::warn!("Original dimension cache unavailable; using memory for this session");
            }
        })
        .ok()?;
        Some(Self(sender))
    }

    pub(crate) fn lookup(&self, keys: Vec<Key>) -> Vec<Option<[u32; 2]>> {
        let (tx, rx) = bounded(1);
        if self.0.send(Command::Read(keys, tx)).is_err() {
            return Vec::new();
        }
        // A database being compacted must not stall an entire listing.
        rx.recv_timeout(Duration::from_millis(250))
            .unwrap_or_default()
    }

    pub(crate) fn save(&self, key: Key, size: [u32; 2]) {
        let _ = self.0.send(Command::Change(Change::Save(key, size)));
    }

    pub(crate) fn forget(&self, path: &Path) {
        let id = ThumbnailDiskCache::hash_path(path);
        let _ = self.0.send(Command::Change(Change::Forget(id)));
    }

    /// Drain the last, possibly small batch on normal exit. A busy cache
    /// must not prevent the application from closing.
    pub(crate) fn shutdown(&self) {
        let (tx, rx) = bounded(1);
        if self.0.send(Command::Shutdown(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_millis(500));
        }
    }
}

fn process(cache: &ThumbnailDiskCache, receiver: Receiver<Command>) -> rusqlite::Result<()> {
    let mut changes = Vec::with_capacity(WRITE_BATCH);
    loop {
        let command = if changes.is_empty() {
            receiver.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            receiver.recv_timeout(Duration::from_millis(30))
        };
        match command {
            Ok(Command::Change(change)) => {
                changes.push(change);
                if changes.len() >= WRITE_BATCH {
                    flush(cache, &mut changes)?;
                }
            }
            Ok(Command::Read(keys, reply)) => {
                flush(cache, &mut changes)?;
                let _ = reply.send(lookup(cache, &keys)?);
            }
            Ok(Command::Shutdown(done)) => {
                flush(cache, &mut changes)?;
                let _ = done.send(());
                return Ok(());
            }
            Err(RecvTimeoutError::Timeout) => flush(cache, &mut changes)?,
            Err(RecvTimeoutError::Disconnected) => return flush(cache, &mut changes),
        }
    }
}

fn lookup(cache: &ThumbnailDiskCache, keys: &[Key]) -> rusqlite::Result<Vec<Option<[u32; 2]>>> {
    let mut results = Vec::with_capacity(keys.len());
    // Release the reader between batches for visible thumbnail loads.
    for chunk in keys.chunks(64) {
        let mut reader = cache.reader.lock();
        let db = reader.transaction()?;
        let mut query = db.prepare_cached(
            "SELECT width, height FROM media_dimensions
             WHERE id = ?1 AND size = ?2 AND modified = ?3 AND created IS ?4
               AND width > 0 AND height > 0",
        )?;
        for key in chunk {
            let version = key.version;
            results.push(
                query
                    .query_row(
                        params![key.id, version.size, version.modified, version.created],
                        |row| Ok([row.get(0)?, row.get(1)?]),
                    )
                    .ok(),
            );
        }
        drop(query);
        db.commit()?;
    }
    Ok(results)
}

fn flush(cache: &ThumbnailDiskCache, changes: &mut Vec<Change>) -> rusqlite::Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let mut db = cache.write_lock();
    let tx = cache.begin_update(&mut db)?;
    {
        let mut save = tx.prepare_cached(
            "INSERT OR REPLACE INTO media_dimensions (id, size, modified, created, width, height)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        let mut forget = tx.prepare_cached("DELETE FROM media_dimensions WHERE id = ?1")?;
        for change in changes.drain(..) {
            match change {
                Change::Save(key, [width, height]) => {
                    let v = key.version;
                    save.execute(params![
                        key.id, v.size, v.modified, v.created, width, height
                    ])?;
                }
                Change::Forget(id) => {
                    forget.execute([id])?;
                }
            }
        }
    }
    // REPLACE gives an updated file a fresh rowid. Limit the span of rowids
    // with a range delete instead of counting or sorting the whole table.
    tx.execute(
        "DELETE FROM media_dimensions WHERE rowid <=
         (SELECT MAX(rowid) FROM media_dimensions) - ?1",
        [MAX_ROWS],
    )?;
    tx.commit()
}
