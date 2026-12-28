//! The UI only updates the queue. Only a holder of `conn` can claim work,
//! commit it and retire its marker. Never wait for `conn` with the queue locked.
use super::{path_key, DirectoryIndex};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::ops::Bound::{Excluded, Unbounded};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};

type Batch = Vec<(PathBuf, bool)>;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Invalidations {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    wake: Option<mpsc::SyncSender<Arc<DirectoryIndex>>>,
    // One entry per directory. A recursive request subsumes an exact one.
    queued: BTreeMap<String, bool>,
    // In-flight or failed. A later event goes into `queued` independently,
    // so an older completion can never acknowledge it.
    blocked: HashMap<String, bool>,
    waiting_writes: HashMap<String, u64>,
    next_write: u64,
}

impl State {
    fn enqueue(&mut self, path: String, recursive: bool) {
        if recursive {
            self.waiting_writes.retain(|dir, _| !dir.starts_with(&path));
        } else {
            self.waiting_writes.remove(&path);
        }
        *self.queued.entry(path).or_default() |= recursive;
    }

    fn recursive(&self, path: &str) -> bool {
        self.queued.get(path) == Some(&true) || self.blocked.get(path) == Some(&true)
    }

    fn claim(&mut self, path: &str) -> bool {
        let recursive = self.recursive(path);
        self.queued.remove(path);
        self.blocked.insert(path.to_owned(), recursive);
        recursive
    }

    fn retire(&mut self, path: &str, recursive: bool) {
        self.blocked.remove(path);
        if recursive && !self.blocked.is_empty() {
            // The committed subtree DELETE also satisfied older failed
            // cleanups below it. New requests are exclusively in `queued`.
            self.blocked.retain(|dir, _| !dir.starts_with(path));
        }
    }
}

impl Invalidations {
    pub(super) fn blocks(&self, key: &str) -> bool {
        let state = self.state.lock();
        if state.queued.is_empty() && state.blocked.is_empty() {
            return false;
        }
        state.queued.contains_key(key)
            || state.blocked.contains_key(key)
            || path_key::ancestors(key)
                .skip(1)
                .any(|dir| state.recursive(dir))
    }

    pub(super) fn register_write(&self, path: &str) -> u64 {
        let mut state = self.state.lock();
        state.next_write = state.next_write.wrapping_add(1);
        let write = state.next_write;
        state.waiting_writes.insert(path.to_owned(), write);
        write
    }

    // Called only after acquiring the connection. A failed transaction leaves
    // its markers in `blocked` until cleanup or a fresh replacement succeeds.
    pub(super) fn begin_write(&self, path: &str, write: u64) -> Option<Vec<String>> {
        let mut state = self.state.lock();
        if state.waiting_writes.get(path) != Some(&write) {
            return None;
        }
        state.waiting_writes.remove(path);
        let mut subtrees = Vec::new();
        for dir in path_key::ancestors(path) {
            if dir != path && !state.recursive(dir) {
                continue;
            }
            if state.claim(dir) {
                subtrees.push(dir.to_owned());
            }
        }
        Some(subtrees)
    }

    pub(super) fn finish_write(&self, path: &str, subtrees: &[String]) {
        let mut state = self.state.lock();
        state.blocked.remove(path);
        for dir in subtrees {
            state.retire(dir, true);
        }
    }
}

impl DirectoryIndex {
    /// Also covers unacknowledged subtree removals and failed transactions,
    /// even if a panel already acknowledged its own dirty version.
    pub(crate) fn requires_rescan(&self, path: &Path) -> bool {
        path.to_str()
            .is_none_or(|dir| self.invalidations.blocks(&path_key::key(dir)))
    }

    /// A full wake channel already guarantees a drain. Even on spawn failure
    /// the queue remains visible to readers and can be retried on the next event.
    pub(crate) fn invalidate_later(self: &Arc<Self>, batch: Batch) -> bool {
        if batch.is_empty() {
            return true;
        }
        let mut state = self.invalidations.state.lock();
        for (path, recursive) in batch {
            // Non-Unicode names cannot be represented in the TEXT index.
            if let Some(dir) = path.to_str() {
                state.enqueue(path_key::key(dir), recursive);
            }
        }
        if let Some(wake) = &state.wake {
            match wake.try_send(Arc::clone(self)) {
                Ok(()) | Err(mpsc::TrySendError::Full(_)) => return true,
                Err(mpsc::TrySendError::Disconnected(_)) => state.wake = None,
            }
        }
        let (sender, receiver) = mpsc::sync_channel::<Arc<Self>>(1);
        if std::thread::Builder::new()
            .name("directory-index-cleanup".into())
            .spawn(move || {
                while let Ok(index) = receiver.recv() {
                    index.drain_invalidations();
                }
            })
            .is_err()
        {
            return false;
        }
        let sent = sender.try_send(Arc::clone(self)).is_ok();
        state.wake = Some(sender);
        sent
    }

    fn drain_invalidations(&self) {
        // Advance past a hot directory even when it is enqueued again during
        // its own DELETE. Wrap around for changes arriving behind the cursor.
        let mut last = None;
        loop {
            let path = {
                let state = self.invalidations.state.lock();
                let after = last.as_ref().map_or(Unbounded, Excluded);
                let Some((path, _)) = state
                    .queued
                    .range::<String, _>((after, Unbounded))
                    .next()
                    .or_else(|| state.queued.first_key_value())
                else {
                    return;
                };
                path.clone()
            };
            if self.cleanup(&path).is_err() {
                log::warn!("[DirectoryIndex] Listing cleanup failed; bypassing index");
            }
            last = Some(path);
        }
    }

    pub fn invalidate(&self, path: &Path) -> rusqlite::Result<()> {
        self.invalidate_now(path, false)
    }

    pub fn invalidate_recursive(&self, path: &Path) -> rusqlite::Result<()> {
        self.invalidate_now(path, true)
    }

    fn invalidate_now(&self, path: &Path, recursive: bool) -> rusqlite::Result<()> {
        let Some(dir) = path.to_str() else {
            return Ok(());
        };
        let key = path_key::key(dir);
        self.invalidations
            .state
            .lock()
            .enqueue(key.clone(), recursive);
        self.cleanup(&key)
    }

    fn cleanup(&self, path: &str) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock();
        let recursive = {
            let mut state = self.invalidations.state.lock();
            // Never act on the wakeup's snapshot. A writer may have taken
            // this invalidation while the worker waited for the connection.
            if !state.queued.contains_key(path) {
                return Ok(());
            }
            state.claim(path)
        };
        // A remove notification may name a file. Check the whole range
        // under the connection lock: a cached child can outlive its parent.
        if !recursive || path_key::has_subtree(&conn, path)? {
            let tx = conn.transaction()?;
            path_key::delete(&tx, path, recursive)?;
            tx.commit()?;
        }
        self.invalidations.state.lock().retire(path, recursive);
        Ok(())
    }
}
