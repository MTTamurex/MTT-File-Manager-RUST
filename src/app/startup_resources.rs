//! Work that can run while eframe prepares the main window. Ownership stays
//! with the launcher across renderer retries until the app creator runs.
use crate::infrastructure::app_state_db::AppStateDb;
use crate::infrastructure::diagnostic_logger::{diag_info, field_duration_ms, field_label};
use crate::infrastructure::directory_index::DirectoryIndex;
use crate::infrastructure::disk_cache::ThumbnailDiskCache;
use crate::infrastructure::folder_compose::FolderComposer;
use crate::infrastructure::icon_disk_cache::IconDiskCache;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Instant;

type ComposedFolder = (FolderComposer, (Vec<u8>, u32, u32));

pub struct StartupResources {
    state_dir: PathBuf,
    state: JoinHandle<rusqlite::Result<AppStateDb>>,
    thumbnails: JoinHandle<rusqlite::Result<ThumbnailDiskCache>>,
    pending: PendingResources,
}

pub(super) struct PendingResources {
    index: JoinHandle<rusqlite::Result<DirectoryIndex>>,
    icons: JoinHandle<IconDiskCache>,
    composer: JoinHandle<Option<ComposedFolder>>,
}

pub(super) struct Stores {
    pub state_dir: PathBuf,
    pub app_state_db: Arc<AppStateDb>,
    pub disk_cache: Arc<ThumbnailDiskCache>,
    pub pending: PendingResources,
}

pub(super) struct ListingResources {
    pub directory_index: Option<Arc<DirectoryIndex>>,
    pub icon_disk_cache: Arc<IconDiskCache>,
    pub folder_composer: Option<Arc<FolderComposer>>,
    pub custom_folder_icon: (Vec<u8>, u32, u32),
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
            pending: PendingResources {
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
            },
        }
    }

    // Migration and preference reads only depend on the two mandatory stores.
    pub(super) fn finish_stores(self) -> Stores {
        let app_state_db = mandatory("AppStateDb", self.state, AppStateDb::new_in_memory);
        let disk_cache = mandatory(
            "ThumbnailDiskCache",
            self.thumbnails,
            ThumbnailDiskCache::new_in_memory,
        );
        Stores {
            state_dir: self.state_dir,
            app_state_db: Arc::new(app_state_db),
            disk_cache: Arc::new(disk_cache),
            pending: self.pending,
        }
    }
}

impl PendingResources {
    pub(super) fn finish(self) -> ListingResources {
        let directory_index = match wait_for("DirectoryIndex", self.index) {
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
        let icons = wait_for("IconDiskCache", self.icons).unwrap_or_else(|panic| {
            log::error!(
                "[STARTUP] IconDiskCache degraded to memory: {}",
                describe_panic(&*panic)
            );
            IconDiskCache::in_memory_fallback()
        });
        let composed = wait_for("FolderComposer", self.composer);
        let (folder_composer, custom_folder_icon) = match composed {
            Ok(Some((composer, icon))) => (Some(Arc::new(composer)), icon),
            Ok(None) => {
                log::error!(
                    "[STARTUP] FolderComposer init failed — folder preview disabled, using placeholder icon"
                );
                (
                    None,
                    crate::infrastructure::folder_compose::placeholder_folder_icon(),
                )
            }
            Err(panic) => {
                log::error!(
                    "[STARTUP] FolderComposer thread panicked: {} — folder preview disabled",
                    describe_panic(panic.as_ref())
                );
                (
                    None,
                    crate::infrastructure::folder_compose::placeholder_folder_icon(),
                )
            }
        };
        ListingResources {
            directory_index,
            icon_disk_cache: Arc::new(icons),
            folder_composer,
            custom_folder_icon,
        }
    }
}

// Measure only the caller's wait. Open time overlaps window creation and
// other resources; fallback construction and migration are separate work.
fn wait_for<T>(resource: &'static str, worker: JoinHandle<T>) -> thread::Result<T> {
    let start = Instant::now();
    let result = worker.join();
    let wait = start.elapsed();
    log::info!("[STARTUP] resource={resource} wait_ms={}", wait.as_millis());
    diag_info(
        "startup",
        "resource_wait",
        &[
            field_label("resource", resource),
            field_duration_ms("wait_ms", wait),
        ],
    );
    result
}

fn describe_panic(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic payload")
}

// Resolve independent workers separately. A failed primary store must use
// its in-memory constructor, never retry or discard another successful open.
fn mandatory<T>(
    component: &'static str,
    worker: JoinHandle<rusqlite::Result<T>>,
    fallback: impl FnOnce() -> rusqlite::Result<T>,
) -> T {
    let failure = match wait_for(component, worker) {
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
