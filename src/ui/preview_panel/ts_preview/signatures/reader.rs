//! Bounded, nonblocking submission of visible-row signature reads.
use super::Status;
use crate::infrastructure::{
    onedrive,
    windows::{file_flags::is_file_unsafe_to_read_fast, mpeg_ts},
};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, OnceLock, Weak};

struct Probe {
    path: PathBuf,
    result: Weak<OnceLock<Status>>,
    ctx: egui::Context,
}

fn read_signature(path: &Path) -> Status {
    if is_file_unsafe_to_read_fast(path) || !onedrive::is_locally_available(path) {
        return Status::Unavailable;
    }
    // File::open shares read, write and delete access. Never start a decoder
    // or acquire an exclusive lock when painting a list of source files.
    match mpeg_ts::probe(path) {
        Ok(true) => Status::Video,
        Ok(false) => Status::Text,
        Err(_) => Status::Unavailable,
    }
}

fn sender() -> Option<&'static mpsc::SyncSender<Probe>> {
    static SENDER: OnceLock<Option<mpsc::SyncSender<Probe>>> = OnceLock::new();
    SENDER
        .get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<Probe>(64);
            std::thread::Builder::new()
                .name("ts-signatures".into())
                .spawn(move || {
                    while let Ok(probe) = rx.recv() {
                        // An invalidation, eviction or authoritative reply detaches
                        // this result, even if the same name has already returned.
                        if let Some(result) = probe.result.upgrade() {
                            let _ = result.set(read_signature(&probe.path));
                        }
                        probe.ctx.request_repaint();
                    }
                })
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

pub(super) fn request(ctx: &egui::Context, path: &Path) -> Result<Arc<OnceLock<Status>>, Status> {
    let sender = sender().ok_or(Status::Unavailable)?;
    let result = Arc::new(OnceLock::new());
    let job = Probe {
        path: path.to_owned(),
        result: Arc::downgrade(&result),
        ctx: ctx.clone(),
    };
    match sender.try_send(job) {
        Ok(()) => Ok(result),
        // The next completion wakes the UI to retry visible rows.
        Err(mpsc::TrySendError::Full(_)) => Err(Status::Loading),
        Err(mpsc::TrySendError::Disconnected(_)) => Err(Status::Unavailable),
    }
}
