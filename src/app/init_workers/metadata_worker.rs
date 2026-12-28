use crate::domain::file_entry::FileVersion;
use crate::infrastructure::{
    io_priority::{IOPriority, ThreadPriorityGuard},
    windows::{extract_media_metadata_cancellable, MediaMetadata},
};
use eframe::egui;
use parking_lot::Mutex;
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
};

#[derive(Clone, Debug)]
pub struct MetadataRead {
    pub id: u64,
    pub path: PathBuf,
    pub version: FileVersion,
    pub classify_only: bool,
}

pub enum MetadataResponse {
    Classified(u64, bool),
    Finished(u64, Box<MediaMetadata>),
}

/// Only the current selection owns a request. A path and an mtime alone
/// cannot distinguish two visits to the same, unchanged file.
pub struct MetadataLoading {
    next_id: u64,
    current: Option<MetadataRead>,
    pending: Arc<Mutex<Option<MetadataRead>>>,
    wake: Option<mpsc::SyncSender<()>>,
}

impl MetadataLoading {
    pub fn current(&self) -> Option<&MetadataRead> {
        self.current.as_ref()
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.current().is_some_and(|read| read.path == path)
    }

    pub fn start(&mut self, path: PathBuf, version: FileVersion, classify_only: bool) -> bool {
        let Some(wake) = &self.wake else {
            return false;
        };
        self.next_id = self.next_id.wrapping_add(1);
        let read = MetadataRead {
            id: self.next_id,
            path,
            version,
            classify_only,
        };
        // One replaceable slot and at most one wake-up, even if a native read
        // is slow. No lock is held during file access, IPC or UI updates.
        *self.pending.lock() = Some(read.clone());
        if let Err(mpsc::TrySendError::Disconnected(_)) = wake.try_send(()) {
            self.cancel();
            return false;
        }
        self.current = Some(read);
        true
    }

    pub fn cancel_path(&mut self, path: &Path) {
        if self.contains(path) {
            self.cancel();
        }
    }

    pub fn cancel(&mut self) {
        self.current = None;
        *self.pending.lock() = None;
    }

    pub fn shutdown(&mut self) {
        self.cancel();
        self.wake = None;
    }

    pub fn finish(&mut self, id: u64) -> Option<MetadataRead> {
        self.current.take_if(|read| read.id == id)
    }
}

type MetadataChannels = (MetadataLoading, mpsc::Receiver<MetadataResponse>);

pub(in crate::app) fn spawn_metadata_worker(ctx: &egui::Context) -> MetadataChannels {
    spawn_worker(
        ctx,
        IOPriority::Background,
        extract_media_metadata_cancellable,
    )
}

/// `priority` controls ordinary metadata reads. A TS request also determines
/// whether Space opens the text viewer or the player.
fn spawn_worker(
    ctx: &egui::Context,
    priority: IOPriority,
    extract: impl Fn(&Path, &dyn Fn() -> bool, bool, &dyn Fn(bool)) -> MediaMetadata + Send + 'static,
) -> MetadataChannels {
    let (wake, ready) = mpsc::sync_channel(1);
    let pending = Arc::new(Mutex::new(None::<MetadataRead>));
    let loading = MetadataLoading {
        next_id: 0,
        current: None,
        pending: pending.clone(),
        wake: Some(wake),
    };
    let (meta_res_tx, meta_res_rx) = mpsc::channel();
    let meta_ctx = ctx.clone();

    let _ = std::thread::Builder::new()
        .name("metadata-worker".to_owned())
        .spawn(move || {
            while ready.recv().is_ok() {
                let Some(read) = pending.lock().clone() else {
                    continue;
                };
                // Keep the supervisor responsive while it starts the helper,
                // observes cancellation and delivers the selected file's type.
                let _priority =
                    (!crate::infrastructure::windows::mpeg_ts::has_ts_extension(&read.path))
                        .then(|| ThreadPriorityGuard::new(priority));
                let cancelled = || pending.lock().as_ref().is_none_or(|r| r.id != read.id);
                let classified = |video| {
                    if !cancelled() {
                        let _ = meta_res_tx.send(MetadataResponse::Classified(read.id, video));
                        meta_ctx.request_repaint();
                    }
                };
                let meta = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    extract(&read.path, &cancelled, read.classify_only, &classified)
                }))
                .unwrap_or_else(|_| {
                    // Keep the worker alive and release the panel's loading marker.
                    log::error!("[MetadataWorker] panic extracting metadata");
                    MediaMetadata::default()
                });
                if pending.lock().take_if(|r| r.id == read.id).is_none() {
                    continue;
                }
                if meta_res_tx
                    .send(MetadataResponse::Finished(read.id, Box::new(meta)))
                    .is_err()
                {
                    break;
                }
                meta_ctx.request_repaint();
            }
        });

    (loading, meta_res_rx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Normal thread priority. With the app's background mode, the worker in
    /// these tests was starved for longer than their timeouts whenever the
    /// full suite kept every core busy with normal-priority test threads.
    const TEST_PRIORITY: IOPriority = IOPriority::Prefetch;

    fn version(modified: u64) -> FileVersion {
        FileVersion {
            modified,
            ..Default::default()
        }
    }

    #[test]
    fn next_selection_interrupts_ts_even_when_it_needs_no_read() {
        let wait = Duration::from_secs(3);
        let (events, observed) = mpsc::channel();
        let (mut active, replies) = spawn_worker(
            &egui::Context::default(),
            TEST_PRIORITY,
            move |path, cancelled, _, _| {
                if path == Path::new("clip.ts") {
                    events.send("started").unwrap();
                    let deadline = Instant::now() + wait;
                    while !cancelled() && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    if cancelled() {
                        events.send("cancelled").unwrap();
                    }
                }
                MediaMetadata::default()
            },
        );
        for classify_only in [true, false] {
            assert!(active.start("clip.ts".into(), version(1), classify_only));
            assert_eq!(observed.recv_timeout(wait).unwrap(), "started");
            if classify_only {
                active.cancel();
            } else {
                assert!(active.start("next.mp4".into(), version(2), false));
            }
            assert_eq!(observed.recv_timeout(wait).unwrap(), "cancelled");
        }
        let MetadataResponse::Finished(id, _) = replies.recv_timeout(wait).unwrap() else {
            panic!("expected the next selection")
        };
        let read = active.finish(id).unwrap();
        assert_eq!(read.path, Path::new("next.mp4"));
        assert_eq!(read.version, version(2));
    }

    #[test]
    fn delayed_reply_cannot_finish_a_second_visit_to_the_same_file() {
        let (mut active, replies) =
            spawn_worker(&egui::Context::default(), TEST_PRIORITY, |_, _, _, _| {
                MediaMetadata::default()
            });
        assert!(active.start("clip.ts".into(), version(1), false));
        let first = active.current().unwrap().id;
        let old = replies.recv_timeout(Duration::from_secs(3)).unwrap();
        active.cancel();
        assert!(active.start("clip.ts".into(), version(1), false));
        let second = active.current().unwrap().id;
        assert!(matches!(old, MetadataResponse::Finished(id, _) if id == first));
        assert!(active.finish(first).is_none());
        assert_eq!(active.finish(second).unwrap().id, second);
    }

    #[test]
    fn cloud_refresh_of_another_path_does_not_interrupt_the_selected_ts() {
        let (started, ready) = mpsc::channel();
        let (resume, go) = mpsc::channel();
        let wait = Duration::from_secs(3);
        let (mut active, replies) = spawn_worker(
            &egui::Context::default(),
            TEST_PRIORITY,
            move |_, cancelled, _, classified| {
                classified(true);
                started.send(()).unwrap();
                go.recv_timeout(wait).unwrap();
                MediaMetadata {
                    width: (!cancelled()).then_some(640),
                    ..Default::default()
                }
            },
        );
        assert!(active.start("clip.ts".into(), version(1), false));
        ready.recv_timeout(wait).unwrap();
        active.cancel_path(Path::new("cloud.mp4"));
        let current = active.current().unwrap().id;
        assert!(
            matches!(replies.recv_timeout(wait).unwrap(), MetadataResponse::Classified(id, true) if id == current)
        );
        resume.send(()).unwrap();
        let MetadataResponse::Finished(id, meta) = replies.recv_timeout(wait).unwrap() else {
            panic!("expected final metadata")
        };
        assert_eq!(id, current);
        assert_eq!(meta.width, Some(640));
    }
}
