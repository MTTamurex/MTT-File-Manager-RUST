use super::background::send_latest;
use crate::domain::file_entry::{is_path_inside_archive, FileEntry};
use crate::infrastructure::windows::mpeg_ts::{has_ts_extension, probe};
use crossbeam_channel::{bounded, Receiver, Sender, TryRecvError};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Loading,
    Video,
    Text,
    Unavailable,
}

struct Request {
    path: PathBuf,
    reply: Sender<Status>,
}

struct Worker {
    sender: Sender<Request>,
    queue: Receiver<Request>,
}

static WORKER: OnceLock<Option<Worker>> = OnceLock::new();

fn request(path: &Path) -> Option<Receiver<Status>> {
    let worker = WORKER
        .get_or_init(|| {
            let (sender, queue) = bounded::<Request>(1);
            let worker_queue = queue.clone();
            std::thread::Builder::new()
                .name("detail-ts-preview".into())
                .spawn(move || {
                    while let Ok(request) = worker_queue.recv() {
                        let status = match probe(&request.path) {
                            Ok(true) => Status::Video,
                            Ok(false) => Status::Text,
                            Err(_) => Status::Unavailable,
                        };
                        let _ = request.reply.send(status);
                    }
                })
                .ok()?;
            Some(Worker { sender, queue })
        })
        .as_ref()?;
    let (reply, receiver) = bounded(1);
    send_latest(
        &worker.sender,
        &worker.queue,
        Request {
            path: path.to_path_buf(),
            reply,
        },
    )
    .ok()?;
    Some(receiver)
}

#[derive(Clone)]
enum Load {
    Pending(Receiver<Status>),
    Ready(Status),
}

impl Load {
    fn start(path: &Path) -> Self {
        request(path)
            .map(Self::Pending)
            .unwrap_or(Self::Ready(Status::Unavailable))
    }
}

#[derive(Clone)]
struct State {
    path: PathBuf,
    size: u64,
    modified: u64,
    created: Option<u64>,
    load: Load,
}

fn state_id() -> egui::Id {
    egui::Id::new("detail_ts_preview_state")
}

pub(crate) fn invalidate(ctx: &egui::Context, path: &Path) {
    if has_ts_extension(path) {
        ctx.data_mut(|data| {
            if data
                .get_temp::<State>(state_id())
                .is_some_and(|state| state.path == path)
            {
                data.remove::<State>(state_id());
            }
        });
    }
}

pub(crate) fn classify(ctx: &egui::Context, file: &FileEntry) -> Option<Status> {
    if file.is_dir || !has_ts_extension(&file.path) || is_path_inside_archive(&file.path) {
        return None;
    }

    let id = state_id();
    let status = ctx.data_mut(|data| {
        let mut state = data
            .get_temp::<State>(id)
            .filter(|state| {
                state.path == file.path
                    && state.size == file.size
                    && state.modified == file.modified
                    && state.created == file.created
            })
            .unwrap_or_else(|| State {
                path: file.path.clone(),
                size: file.size,
                modified: file.modified,
                created: file.created,
                load: Load::start(&file.path),
            });
        let status = match &state.load {
            Load::Ready(status) => *status,
            Load::Pending(receiver) => match receiver.try_recv() {
                Ok(status) => status,
                Err(TryRecvError::Empty) => Status::Loading,
                // Superseded by a newer selection; retry if this file is still shown.
                Err(TryRecvError::Disconnected) => {
                    state.load = Load::start(&file.path);
                    match state.load {
                        Load::Pending(_) => Status::Loading,
                        Load::Ready(status) => status,
                    }
                }
            },
        };
        if status != Status::Loading {
            state.load = Load::Ready(status);
        }
        data.insert_temp(id, state);
        status
    });
    if status == Status::Loading {
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    Some(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn wait_for_classification(ctx: &egui::Context, file: &FileEntry) -> Status {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let status = classify(ctx, file).expect("TS classification");
            if status != Status::Loading {
                return status;
            }
            assert!(Instant::now() < deadline, "TS classification timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn reclassifies_ts_after_a_file_change() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.TS");
        std::fs::write(&path, b"Graph.draw();").unwrap();
        let file = FileEntry::from_path(path.clone(), false);
        assert_eq!(wait_for_classification(&ctx, &file), Status::Text);
        assert_eq!(classify(&ctx, &file), Some(Status::Text));

        let mut bytes = [0xff; 188 * 3];
        for packet in bytes.as_chunks_mut::<188>().0 {
            packet[..4].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
        }
        std::fs::write(&path, bytes).unwrap();
        let file = FileEntry::from_path(path.clone(), false);
        assert_eq!(wait_for_classification(&ctx, &file), Status::Video);

        invalidate(&ctx, &path);
        assert!(ctx.data(|data| data.get_temp::<State>(state_id()).is_none()));
    }
}
