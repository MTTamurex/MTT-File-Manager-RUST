//! Work that can run while eframe prepares the main window. Ownership stays
//! with the launcher across renderer retries until the app creator runs.
use crate::infrastructure::app_state_db::AppStateDb;
use crate::infrastructure::directory_index::DirectoryIndex;
use crate::infrastructure::disk_cache::ThumbnailDiskCache;
use crate::infrastructure::folder_compose::FolderComposer;
use crate::infrastructure::icon_disk_cache::IconDiskCache;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

type ComposedFolder = (FolderComposer, (Vec<u8>, u32, u32));

pub struct StartupResources {
    state_dir: PathBuf,
    state: JoinHandle<rusqlite::Result<AppStateDb>>,
    thumbnails: JoinHandle<rusqlite::Result<ThumbnailDiskCache>>,
    index: JoinHandle<rusqlite::Result<DirectoryIndex>>,
    icons: JoinHandle<IconDiskCache>,
    composer: JoinHandle<Option<ComposedFolder>>,
}

pub(super) struct Stores {
    pub state_dir: PathBuf,
    pub app_state_db: Arc<AppStateDb>,
    pub disk_cache: Arc<ThumbnailDiskCache>,
    pub directory_index: Option<Arc<DirectoryIndex>>,
    pub icon_disk_cache: Arc<IconDiskCache>,
}

impl StartupResources {
    pub fn start() -> Self {
        let base = dirs::data_local_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("MTT-File-Manager");
        Self::start_in(base)
    }

    fn start_in(base: PathBuf) -> Self {
        let state_dir = base.join("state");
        let state = state_dir.clone();
        let thumbnails = base.join("thumbnails");
        let cache = base.join("cache");
        Self {
            state_dir,
            state: thread::spawn(move || AppStateDb::new(state)),
            thumbnails: thread::spawn(move || ThumbnailDiskCache::new(thumbnails)),
            index: thread::spawn(move || {
                let _ = std::fs::create_dir_all(&cache);
                DirectoryIndex::open(&cache.join("directory_cache.db"))
            }),
            icons: thread::spawn(move || IconDiskCache::new(&base)),
            composer: thread::spawn(|| {
                let composer = FolderComposer::try_new()?;
                let icon = composer.compose_empty();
                Some((composer, icon))
            }),
        }
    }

    pub(super) fn finish(self) -> (Stores, JoinHandle<Option<ComposedFolder>>) {
        let app_state_db = mandatory("AppStateDb", self.state, AppStateDb::new_in_memory);
        let disk_cache = mandatory(
            "ThumbnailDiskCache",
            self.thumbnails,
            ThumbnailDiskCache::new_in_memory,
        );
        let directory_index = match self.index.join() {
            Ok(Ok(index)) => Some(Arc::new(index)),
            Ok(Err(error)) => {
                log::warn!("[STARTUP] DirectoryIndex disabled: {error}");
                None
            }
            Err(panic) => {
                log::error!(
                    "[STARTUP] DirectoryIndex disabled: {}",
                    describe_panic(&*panic)
                );
                None
            }
        };
        let icons = self.icons.join().unwrap_or_else(|panic| {
            log::error!(
                "[STARTUP] IconDiskCache degraded to memory: {}",
                describe_panic(&*panic)
            );
            IconDiskCache::in_memory_fallback()
        });
        let stores = Stores {
            state_dir: self.state_dir,
            app_state_db: Arc::new(app_state_db),
            disk_cache: Arc::new(disk_cache),
            directory_index,
            icon_disk_cache: Arc::new(icons),
        };
        (stores, self.composer)
    }
}

pub(super) fn describe_panic(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic payload")
}

// Resolve independent workers separately. A failed primary store must use
// its in-memory constructor, never retry or discard another successful open.
fn mandatory<T>(
    component: &str,
    worker: JoinHandle<rusqlite::Result<T>>,
    fallback: impl FnOnce() -> rusqlite::Result<T>,
) -> T {
    let failure = match worker.join() {
        Ok(Ok(store)) => return store,
        Ok(Err(error)) => format!("open error: {error}"),
        Err(panic) => format!("panic: {}", describe_panic(&*panic)),
    };
    log::error!(
        "[STARTUP] {component} primary init failed ({failure}). Building in-memory fallback."
    );
    match fallback() {
        Ok(store) => {
            log::warn!("[STARTUP] {component} running from memory; changes will not persist");
            store
        }
        Err(error) => {
            log::error!("[STARTUP] {component} in-memory fallback failed: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successful_open_is_reused_and_failures_take_the_fallback() {
        assert_eq!(mandatory("test", thread::spawn(|| Ok(1)), || panic!()), 1);
        let error = thread::spawn(|| Err(rusqlite::Error::InvalidQuery));
        assert_eq!(mandatory("test", error, || Ok(2)), 2);
        let panic = thread::spawn(|| panic!("test failure"));
        assert_eq!(mandatory("test", panic, || Ok(3)), 3);
    }
}
