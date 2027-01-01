//! Manual refresh from the details panel. The player stays paused while a
//! worker receives the frame, resizes it and replaces the cached WebP.
use super::{ImageViewerApp, PathBuf, ThumbnailData, ThumbnailPriority};
use crate::domain::file_entry::FileEntry;
use crate::domain::thumbnail::{premultiply_rgba_in_place, DETAIL_PREVIEW_SIZE};
use crate::infrastructure::disk_cache::{ThumbnailDiskCache, ThumbnailExtraction, ThumbnailSource};
use crate::infrastructure::onedrive::{onedrive_metadata, IoTimeoutResult};
use crate::ui::components::MediaPreview;
use mtt_mpv_thumbnail::PlayerFrame;
use rust_i18n::t;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, UNIX_EPOCH};

impl ImageViewerApp {
    pub(crate) fn regenerate_file_thumbnail(&mut self, path: PathBuf, is_owner: bool) {
        if let (true, Some(MediaPreview::Video(player)), Some(file)) = (
            is_owner && self.show_thumbnails,
            self.media_preview.as_ref(),
            self.selected_file.as_ref().filter(|file| file.path == path),
        ) {
            // Bound the number of full-resolution screenshots held by mpv.
            if self.paused_thumbnail.is_some() && player.path == path {
                self.notifications.info(t!("panels.refreshing_thumbnail"));
                return;
            }
            match player.request_thumbnail_frame(&path) {
                Ok(Some(frame)) => {
                    self.save_paused_thumbnail(file.clone(), frame);
                    return;
                }
                Err(()) => {
                    self.notifications
                        .error(t!("panels.paused_thumbnail_failed"));
                    return;
                }
                Ok(None) => {}
            }
        }

        // Automatic regeneration must miss the old row on the first worker read.
        self.disk_cache.remove_cache_for_path(&path);
        self.invalidate_thumbnail_paths([&path]);
        self.selected_thumbnail = None;
        self.cache_manager.loading_set.insert(path.clone());
        self.request_thumbnail_load_with_modified(path, DETAIL_PREVIEW_SIZE, 0);
        self.notifications.info(t!("panels.refreshing_thumbnail"));
    }

    fn save_paused_thumbnail(&mut self, file: FileEntry, frame: PlayerFrame) {
        let cache = self.disk_cache.clone();
        let job = cache.begin_manual_thumbnail(&file.path);
        let epoch = self
            .thumbnail_request_epochs
            .get(&file.path)
            .copied()
            .unwrap_or(0);
        let generation = self.generation;
        let deleting = self.file_operation_state.pending_deletions.clone();
        let ctx = self.ui_ctx.clone();
        let (sender, receiver) = mpsc::channel();
        let worker = crate::spawn_named("paused-thumbnail", move || {
            let result = frame
                .receive(DETAIL_PREVIEW_SIZE, Duration::from_secs(5))
                .ok()
                .filter(|_| !deleting.contains_key(&file.path))
                .and_then(|image| store_frame(&cache, &job, file, image, generation, epoch));
            let _ = sender.send(result);
            ctx.request_repaint();
        });
        if worker.is_ok() {
            self.paused_thumbnail = Some(receiver);
        } else {
            self.notifications
                .error(t!("panels.paused_thumbnail_failed"));
        }
    }

    pub(in crate::app::operations) fn poll_paused_thumbnail(&mut self) {
        let Some(receiver) = &self.paused_thumbnail else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
        };
        self.paused_thumbnail = None;
        let Some(mut data) = result else {
            self.notifications
                .error(t!("panels.paused_thumbnail_failed"));
            return;
        };
        if self
            .thumbnail_request_epochs
            .get(&data.path)
            .copied()
            .unwrap_or(0)
            != data.request_epoch
        {
            return;
        }

        // Only retire old textures, failed markers and pending uploads after
        // SQLite committed. The selection may have moved in the meantime.
        self.invalidate_thumbnail_paths([&data.path]);
        if self
            .selected_file
            .as_ref()
            .is_some_and(|file| file.path == data.path)
        {
            self.selected_thumbnail = None;
        }
        if self.show_thumbnails {
            data.request_epoch = self.thumbnail_request_epochs[&data.path];
            self.queue_cached_thumbnail_upload(data, DETAIL_PREVIEW_SIZE);
        }
        self.notifications
            .success(t!("panels.paused_thumbnail_saved"));
    }
}

fn store_frame(
    cache: &ThumbnailDiskCache,
    job: &ThumbnailExtraction,
    file: FileEntry,
    mut image: image::RgbaImage,
    generation: usize,
    request_epoch: u64,
) -> Option<ThumbnailData> {
    let IoTimeoutResult::Ok(metadata) = onedrive_metadata(&file.path) else {
        return None;
    };
    let modified = metadata.modified().ok()?;
    let seconds =
        |time: std::time::SystemTime| time.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs());
    if !metadata.is_file()
        || (file.size != 0 && file.size != metadata.len())
        || (file.modified != 0 && seconds(modified) != Some(file.modified))
        || (file.created.is_some() && metadata.created().ok().and_then(seconds) != file.created)
    {
        return None;
    }
    let (width, height) = image.dimensions();
    cache
        .put_versioned(
            &file.path,
            ThumbnailSource::from_metadata(&metadata, modified),
            DETAIL_PREVIEW_SIZE,
            &image,
            [width, height],
            Some(job),
        )
        .ok()??;
    premultiply_rgba_in_place(&mut image);
    Some(ThumbnailData {
        path: file.path,
        image_data: image.into_raw().into(),
        width,
        height,
        requested_bucket: DETAIL_PREVIEW_SIZE,
        generation,
        request_epoch,
        priority: ThumbnailPriority::Interactive,
        not_found: false,
        premultiplied: true,
    })
}

#[cfg(test)]
mod tests;
