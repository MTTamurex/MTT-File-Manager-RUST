use crate::domain::file_entry::{is_path_inside_archive, FileEntry, FileVersion as Version};
use crate::infrastructure::windows::mpeg_ts::has_ts_extension;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

mod signatures;
mod thumbnail;
pub(crate) use signatures::{for_path, observe, observe_search_result};
pub(crate) use thumbnail::poll_cached_thumbnail;

const RETRY_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Loading,
    Video,
    Text,
    Unavailable,
}

impl Status {
    pub(crate) fn label(self) -> Option<&'static str> {
        match self {
            Self::Text => Some("TypeScript"),
            Self::Video => Some("MPEG-TS"),
            Self::Loading | Self::Unavailable => None,
        }
    }
}

pub(crate) fn row_label(ctx: &egui::Context, path: &Path) -> Option<&'static str> {
    for_path(ctx, path).and_then(Status::label)
}

/// A cached image can be displayed before the signature is known. Only a
/// confirmed video can start playback or extract a new frame.
pub(crate) fn allows_thumbnail(file: &FileEntry, status: Option<Status>) -> bool {
    status.map_or_else(
        || !has_ts_extension(&file.path) && file.is_media(),
        |status| status != Status::Text,
    )
}

/// Only a confirmed TS video should start a media request from a visible row.
pub(crate) fn row_is_media(ctx: &egui::Context, file: &FileEntry) -> bool {
    observe(ctx, file).map_or_else(|| file.is_media(), |status| status == Status::Video)
}

/// Overscan and prefetch can reuse a signature, but never start a probe.
pub(crate) fn known_media(ctx: &egui::Context, file: &FileEntry) -> bool {
    if has_ts_extension(&file.path) {
        !file.is_dir && signatures::confirmed(ctx, file) == Some(Status::Video)
    } else {
        file.is_media()
    }
}

pub(crate) fn waiting_for_write(ctx: &egui::Context, path: &Path) -> bool {
    let Some(delay) = crate::infrastructure::windows::file_flags::recent_write_delay(path) else {
        return false;
    };
    crate::ui::app_impl::request_after_delay(ctx, delay);
    true
}

/// Windows has only one association for .ts. When it disagrees with the
/// content, use a related file type's shell icon without opening a real path.
pub(crate) fn shell_icon_path<'a>(ctx: &egui::Context, path: &'a Path) -> &'a Path {
    match for_path(ctx, path) {
        Some(Status::Text) if crate::infrastructure::windows::is_video_extension("ts") => {
            Path::new("*.tsx")
        }
        Some(Status::Video) if !crate::infrastructure::windows::is_video_extension("ts") => {
            Path::new("*.m2ts")
        }
        Some(Status::Unavailable | Status::Loading) => Path::new("*.unknown"),
        None if has_ts_extension(path) && !is_path_inside_archive(path) => Path::new("*.unknown"),
        _ => path,
    }
}

#[derive(Clone)]
struct State {
    path: PathBuf,
    version: Version,
    status: Status,
    retry_at: Option<Instant>,
    open_when_ready: bool,
    thumbnail: Option<thumbnail::Lookup>,
}

impl State {
    fn matches(&self, file: &FileEntry) -> bool {
        self.path == file.path && self.version == Version::from(file)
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
        signatures::invalidate(ctx, path);
        super::text_preview::invalidate(ctx, path);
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

fn selection(ctx: &egui::Context, file: &FileEntry) -> Option<State> {
    if !has_ts_extension(&file.path) {
        return None;
    }
    ctx.data(|data| {
        data.get_temp::<State>(state_id())
            .filter(|state| state.matches(file))
    })
}

pub(crate) fn status(ctx: &egui::Context, file: &FileEntry) -> Option<Status> {
    selection(ctx, file).map(|state| state.status)
}

pub(crate) fn set_status(ctx: &egui::Context, file: &FileEntry, status: Status) {
    if matches!(status, Status::Text | Status::Video) {
        signatures::remember(ctx, file, status);
    }
    ctx.data_mut(|data| {
        // Classification can finish before the cache read. Keep that read
        // across the transition, unless the file turned out to be source code.
        let previous = data
            .get_temp::<State>(state_id())
            .filter(|state| state.matches(file));
        let open_when_ready = status != Status::Unavailable
            && previous.as_ref().is_some_and(|state| state.open_when_ready);
        let thumbnail = previous
            .filter(|_| status != Status::Text)
            .and_then(|state| state.thumbnail);
        data.insert_temp(
            state_id(),
            State {
                path: file.path.clone(),
                version: file.into(),
                status,
                retry_at: (status == Status::Unavailable).then(|| Instant::now() + RETRY_DELAY),
                open_when_ready,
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
    let state = selection(ctx, file);
    let current = state.as_ref().map(|state| state.status);
    if matches!(current, Some(Status::Text | Status::Video)) {
        return current;
    }
    if let Some(known) = signatures::confirmed(ctx, file) {
        set_status(ctx, file, known);
        return Some(known);
    }
    // A selection can be outside the visible rows or have no timestamp.
    // Retry on a later UI pass without scheduling periodic disk probes.
    if current.is_none()
        || state
            .and_then(|s| s.retry_at)
            .is_some_and(|at| Instant::now() >= at)
    {
        set_status(ctx, file, Status::Loading);
        ctx.request_repaint();
        return Some(Status::Loading);
    }
    current
}

/// A Space press during classification belongs to this visit to the file.
pub(crate) fn defer_open(ctx: &egui::Context, file: &FileEntry) {
    ctx.data_mut(|data| {
        if let Some(mut state) = data
            .get_temp::<State>(state_id())
            .filter(|s| s.matches(file))
        {
            state.open_when_ready = true;
            data.insert_temp(state_id(), state);
        }
    });
    ctx.request_repaint();
}

pub(crate) fn take_deferred_open(ctx: &egui::Context, file: &FileEntry) -> bool {
    ctx.data_mut(|data| {
        let Some(mut state) = data
            .get_temp::<State>(state_id())
            .filter(|s| s.matches(file))
        else {
            return false;
        };
        if !state.open_when_ready || state.status == Status::Loading {
            return false;
        }
        let open = matches!(state.status, Status::Text | Status::Video);
        state.open_when_ready = false;
        data.insert_temp(state_id(), state);
        open
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offscreen_selection_recovers_without_replaying_a_failed_space_press() {
        let ctx = egui::Context::default();
        let file = FileEntry::from_path("file.ts".into(), false);
        set_status(&ctx, &file, Status::Loading);
        defer_open(&ctx, &file);
        set_status(&ctx, &file, Status::Unavailable);
        assert_eq!(classify(&ctx, &file), Some(Status::Unavailable));
        let mut state = selection(&ctx, &file).unwrap();
        state.retry_at = Some(Instant::now());
        ctx.data_mut(|data| data.insert_temp(state_id(), state));
        assert_eq!(classify(&ctx, &file), Some(Status::Loading));
        assert!(selection(&ctx, &file).unwrap().retry_at.is_none());
        set_status(&ctx, &file, Status::Video);
        assert!(!take_deferred_open(&ctx, &file));
    }

    #[test]
    fn space_waits_for_the_signature_once_and_never_follows_a_changed_selection() {
        let ctx = egui::Context::default();
        let file = FileEntry::from_path("file.TS".into(), false);
        for status in [Status::Text, Status::Video, Status::Unavailable] {
            set_status(&ctx, &file, Status::Loading);
            defer_open(&ctx, &file);
            assert!(!take_deferred_open(&ctx, &file));
            set_status(&ctx, &file, status);
            assert_eq!(
                take_deferred_open(&ctx, &file),
                status != Status::Unavailable
            );
            assert!(!take_deferred_open(&ctx, &file));
        }
        set_status(&ctx, &file, Status::Loading);
        defer_open(&ctx, &file);
        retain_selection(&ctx, Some(Path::new("other.ts")));
        set_status(&ctx, &file, Status::Video);
        assert!(!take_deferred_open(&ctx, &file));
        defer_open(&ctx, &file);
        let mut replacement = file;
        replacement.size += 1;
        set_status(&ctx, &replacement, Status::Text);
        assert!(!take_deferred_open(&ctx, &replacement));
    }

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
