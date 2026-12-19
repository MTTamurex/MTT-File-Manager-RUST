use crate::domain::file_entry::{is_path_inside_archive, FileEntry};
use crate::infrastructure::windows::mpeg_ts::has_ts_extension;
use eframe::egui;
use std::path::{Path, PathBuf};

mod thumbnail;
pub(crate) use thumbnail::poll_cached_thumbnail;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Loading,
    Video,
    Text,
    Unavailable,
}

/// A cached image can be displayed before the signature is known. Only a
/// confirmed video can start playback or extract a new frame.
pub(crate) fn allows_thumbnail(file: &FileEntry, status: Option<Status>) -> bool {
    status.map_or_else(|| file.is_media(), |status| status != Status::Text)
}

#[derive(Clone)]
struct State {
    path: PathBuf,
    size: u64,
    modified: u64,
    created: Option<u64>,
    status: Status,
    thumbnail: Option<thumbnail::Lookup>,
}

impl State {
    fn matches(&self, file: &FileEntry) -> bool {
        self.path == file.path
            && self.size == file.size
            && self.modified == file.modified
            && self.created == file.created
    }
}

fn state_id() -> egui::Id {
    egui::Id::new("detail_ts_preview_state")
}

pub(crate) fn retain_selection(ctx: &egui::Context, selected: Option<&Path>) {
    ctx.data_mut(|data| {
        if data
            .get_temp::<State>(state_id())
            .is_some_and(|state| selected != Some(state.path.as_path()))
        {
            data.remove::<State>(state_id());
        }
    });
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

pub(crate) fn status(ctx: &egui::Context, file: &FileEntry) -> Option<Status> {
    ctx.data(|data| {
        data.get_temp::<State>(state_id())
            .filter(|state| state.matches(file))
            .map(|state| state.status)
    })
}

pub(crate) fn set_status(ctx: &egui::Context, file: &FileEntry, status: Status) {
    ctx.data_mut(|data| {
        // Classification can finish before the cache read. Keep that read
        // across the transition, unless the file turned out to be source code.
        let thumbnail = data
            .get_temp::<State>(state_id())
            .filter(|state| status != Status::Text && state.matches(file))
            .and_then(|state| state.thumbnail);
        data.insert_temp(
            state_id(),
            State {
                path: file.path.clone(),
                size: file.size,
                modified: file.modified,
                created: file.created,
                status,
                thumbnail,
            },
        );
    });
}

/// The toolbar and preview share the selection's supervised metadata request.
/// Register interest even when only the toolbar is visible; never open files here.
pub(crate) fn classify(ctx: &egui::Context, file: &FileEntry) -> Option<Status> {
    if file.is_dir || !has_ts_extension(&file.path) || is_path_inside_archive(&file.path) {
        return None;
    }
    Some(status(ctx, file).unwrap_or_else(|| {
        set_status(ctx, file, Status::Loading);
        ctx.request_repaint();
        Status::Loading
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reclassifies_ts_after_a_file_change() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.TS");
        std::fs::write(&path, b"Graph.draw();").unwrap();
        let file = FileEntry::from_path(path.clone(), false);
        assert_eq!(classify(&ctx, &file), Some(Status::Loading));
        set_status(&ctx, &file, Status::Text);
        assert_eq!(classify(&ctx, &file), Some(Status::Text));

        let mut file = file;
        file.size += 1;
        assert_eq!(classify(&ctx, &file), Some(Status::Loading));
        set_status(&ctx, &file, Status::Video);
        assert_eq!(classify(&ctx, &file), Some(Status::Video));

        invalidate(&ctx, &path);
        assert!(ctx.data(|data| data.get_temp::<State>(state_id()).is_none()));
    }
}
