use super::{ImageViewerApp, Path};
use crate::app::state::visible_items_for_snapshot;
use crate::domain::file_entry::FileEntry;
use crate::ui::cache::CacheManager;
use crate::workers::folder_preview_worker::FolderPreviewRequest;
use crossbeam_channel::{Sender, TrySendError};
use std::path::PathBuf;

/// A result can be checked without cloning the cover or walking the same
/// listing again to determine whether the folder is still present.
pub(in crate::app::operations) struct FolderPreviewListing<'a> {
    pub relevant: bool,
    /// An unlisted path may be resolved by the worker. A listed folder
    /// without a hint waits for the cover resolver.
    pub cover: Option<Option<&'a Path>>,
}

fn lookup<'a>(
    path: &Path,
    active: &'a [FileEntry],
    rendered: &'a [FileEntry],
    inactive: &'a [FileEntry],
    inactive_rendered: &'a [FileEntry],
    selected: Option<&'a FileEntry>,
) -> FolderPreviewListing<'a> {
    // A file replacing a directory also supersedes the previous rendered row.
    let matches = |item: &&FileEntry| item.path == path;
    let needs_hint = |item: &FileEntry| item.is_dir && item.folder_cover.is_none();
    let current = active.iter().find(matches);
    let other = if current.is_none_or(needs_hint) {
        inactive.iter().find(matches)
    } else {
        None
    };
    // While a listing is being streamed its previous rows can still be
    // displayed in either panel. A current listing always takes precedence.
    let active_row = current.or_else(|| rendered.iter().find(matches));
    let other_row =
        if active_row.is_none() || (other.is_none() && active_row.is_some_and(needs_hint)) {
            inactive_rendered.iter().find(matches)
        } else {
            None
        };
    let visible = active_row.or(other_row);
    let selected = selected.filter(|item| item.is_dir && item.path == path);
    let item = current
        .or(other)
        .or(visible)
        .or_else(|| selected.filter(|item| item.folder_cover.is_some()));
    if item.is_some_and(|item| !item.is_dir) {
        return FolderPreviewListing {
            relevant: false,
            cover: Some(None),
        };
    }
    let relevant = visible.is_some_and(|item| item.is_dir) || selected.is_some();
    let cover = item.filter(|item| !item.is_archive()).map(|item| {
        // Only fall back to a pane's rendered row while its current listing
        // lacks that path. Its own new row can explicitly supersede the hint.
        item.folder_cover.as_deref().or_else(|| {
            [active_row, other.or(other_row)]
                .into_iter()
                .flatten()
                .filter(|entry| entry.is_dir)
                .find_map(|entry| entry.folder_cover.as_deref())
        })
    });
    FolderPreviewListing { relevant, cover }
}

impl ImageViewerApp {
    pub(in crate::app::operations) fn queue_folder_preview(
        &mut self,
        path: &PathBuf,
        size_px: u32,
        cover: Option<PathBuf>,
    ) -> Result<(), TrySendError<()>> {
        enqueue(
            &mut self.cache_manager,
            &self.folder_preview_sender,
            path,
            size_px,
            cover,
        )
    }

    pub(in crate::app::operations) fn folder_preview_listing(
        &self,
        path: &Path,
    ) -> FolderPreviewListing<'_> {
        // While one pane reloads, the other can still have the only cover hint.
        let inactive = self.dual_panel_inactive_state.as_ref();
        lookup(
            path,
            &self.all_items,
            &self.items,
            inactive.map_or(&[], |panel| panel.all_items.as_slice()),
            inactive.map_or(&[], visible_items_for_snapshot),
            self.selected_file
                .as_ref()
                .filter(|entry| entry.path == path)
                .or_else(|| inactive.and_then(|panel| panel.selected_file.as_ref())),
        )
    }
}

fn enqueue(
    cache: &mut CacheManager,
    sender: &Sender<FolderPreviewRequest>,
    path: &PathBuf,
    size_px: u32,
    cover: Option<PathBuf>,
) -> Result<(), TrySendError<()>> {
    if !cache.start_folder_preview_loading(path.clone()) {
        return Err(TrySendError::Full(()));
    }
    let bucket = crate::workers::thumbnail::processing::get_bucket_size(size_px);
    let request = FolderPreviewRequest::new(path.clone(), size_px, cover);
    let request = if cache.folder_preview_requires_validation(path) {
        request.require_validation(true)
    } else if let Some(texture) = cache
        .folder_preview_cache
        .peek(path)
        .filter(|texture| texture.needs_recheck() && texture.size()[0] >= bucket as usize)
    {
        request.recheck_texture(texture.validation_source())
    } else {
        request.with_cached_preview(cache.get_folder_preview_rgba(path).cloned())
    };
    let token = request.validity.clone();
    if let Err(error) = sender.try_send(request) {
        cache.finish_folder_preview_loading(path);
        return Err(if error.is_full() {
            TrySendError::Full(())
        } else {
            TrySendError::Disconnected(())
        });
    }
    // A rejected upgrade must leave the previous validation and cooldown intact.
    cache.folder_preview_requests.replace(path, &token);
    cache.note_folder_preview_request_sent(path, bucket);
    Ok(())
}

#[test]
fn folder_preview_retained_texture_notices_a_thumbnail_replaced_by_another_window() {
    use crate::app::init_workers::spawn_folder_preview_workers;
    use crate::infrastructure::disk_cache::ThumbnailDiskCache;
    use crate::infrastructure::folder_compose::FolderComposer;
    use crate::workers::folder_preview_worker::FolderPreviewTraceCounters;
    use eframe::egui;
    use std::sync::Arc;
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    let cover = folder.join("image.png");
    std::fs::write(&cover, b"image").unwrap();
    let modified = cover.metadata().unwrap().modified().unwrap();
    let disk = Arc::new(ThumbnailDiskCache::new(dir.path().join("cache")).unwrap());
    let other = ThumbnailDiskCache::new(dir.path().join("cache")).unwrap();
    let ctx = egui::Context::default();
    let trace = Arc::new(FolderPreviewTraceCounters::default());
    let (requests, results) = spawn_folder_preview_workers(
        &ctx,
        disk.clone(),
        Some(Arc::new(FolderComposer::try_new().unwrap())),
        trace.clone(),
    );
    let write = |red| {
        other
            .put(
                &cover,
                modified,
                512,
                &[red, 40, 80, 255].repeat(16 * 16),
                16,
                16,
            )
            .unwrap()
    };
    let mut cache = CacheManager::new();
    let timeout = Duration::from_secs(10);
    write(10);
    enqueue(&mut cache, &requests, &folder, 512, Some(cover.clone())).unwrap();
    let first = results.recv_timeout(timeout).unwrap();
    let image = first.image.unwrap();
    let texture = ctx.load_texture("preview", image.clone(), egui::TextureOptions::LINEAR);
    cache.finish_folder_preview_loading(&folder);
    cache.put_folder_preview_for_cover(
        folder.clone(),
        texture.clone(),
        Some(cover.clone()),
        first.cache_source,
        first.placeholder,
    );
    cache.cancel_folder_preview_jobs();
    let needs_check = |cache: &CacheManager| {
        cache
            .folder_preview_cache
            .peek(&folder)
            .unwrap()
            .needs_recheck()
    };
    assert!(needs_check(&cache));
    enqueue(&mut cache, &requests, &folder, 512, Some(cover.clone())).unwrap();
    let unchanged = results.recv_timeout(timeout).unwrap();
    assert!(unchanged.image.is_none() && unchanged.cache_source.is_some());
    assert!(!unchanged.retry_after_source_change);
    assert!(!needs_check(&cache));
    cache.finish_folder_preview_loading(&folder);
    cache.cancel_folder_preview_jobs();
    write(220);
    assert!(!disk.has_changed_covers());
    assert!(cache.get_folder_preview_rgba(&folder).is_none());
    assert_eq!(
        cache.get_folder_preview(&folder).unwrap().id(),
        texture.id()
    );
    enqueue(&mut cache, &requests, &folder, 512, Some(cover)).unwrap();
    let updated = results.recv_timeout(timeout).unwrap();
    assert_ne!(updated.image.as_ref().unwrap(), &image);
    assert!(!updated.should_keep_texture(texture.size()));
    assert_eq!(trace.take_snapshot().composes, 2);
    drop(requests);
    assert!(matches!(
        results.recv_timeout(timeout),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn folder_preview_only_an_accepted_upgrade_supersedes_the_previous_validation() {
    let mut cache = CacheManager::new();
    let path = PathBuf::from("folder");
    let (tx, rx) = crossbeam_channel::bounded(1);
    enqueue(&mut cache, &tx, &path, 128, None).unwrap();
    // The cached image has been displayed; its confirmation is still in flight.
    cache.finish_folder_preview_loading(&path);
    cache.mark_folder_preview_pending(&path);
    assert!(enqueue(&mut cache, &tx, &path, 512, None)
        .unwrap_err()
        .is_full());
    assert!(!cache.is_folder_preview_loading(&path));
    assert!(!cache.should_throttle_folder_preview_request(&path, 512));
    let old = rx.try_recv().unwrap();
    assert!(old.validity.is_current());
    enqueue(&mut cache, &tx, &path, 512, None).unwrap();
    let upgrade = rx.try_recv().unwrap();
    assert!(!old.validity.is_current());
    assert!(upgrade.validity.is_current());
    assert!(cache.is_folder_preview_loading(&path));
    cache.invalidate_folder_preview(&path);
    assert!(!upgrade.validity.is_current());
}

#[test]
fn folder_preview_reloading_listing_does_not_mask_the_other_panels_cover() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("folder");
    let active = [FileEntry::from_path(path.clone(), true)];
    let mut inactive = active.clone();
    let cover = path.join("cover.jpg");
    inactive[0].folder_cover = Some(cover.clone());
    let other = lookup(&path, &active, &[], &inactive, &inactive, None);
    assert!(other.relevant);
    assert_eq!(other.cover, Some(Some(cover.as_path())));
    assert_eq!(
        lookup(&path, &active, &inactive, &[], &[], None).cover,
        Some(None)
    );
    assert_eq!(lookup(&path, &[], &[], &[], &[], None).cover, None);
    assert!(!lookup(&path, &[], &[], &inactive, &[], None).relevant);
    assert!(lookup(&path, &[], &[], &inactive, &inactive, None).relevant);
    let mut fresh = active;
    let next = path.join("next.jpg");
    fresh[0].folder_cover = Some(next.clone());
    assert_eq!(
        lookup(&path, &fresh, &inactive, &[], &[], None).cover,
        Some(Some(next.as_path()))
    );
}

#[test]
fn folder_preview_use_the_visible_hint_during_an_inactive_panel_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("folder");
    let mut item = FileEntry::from_path(path.clone(), true);
    let cover = path.join("image.png");
    item.folder_cover = Some(cover.clone());
    let visible = [item];
    for listing in [
        lookup(&path, &[], &visible, &[], &[], None),
        lookup(&path, &[], &[], &[], &visible, None),
        lookup(&path, &[], &[], &[], &[], Some(&visible[0])),
    ] {
        assert!(listing.relevant);
        assert_eq!(listing.cover, Some(Some(cover.as_path())));
    }
}

#[test]
fn folder_preview_reloading_pane_can_supply_the_only_rendered_cover() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("folder");
    let waiting = [FileEntry::from_path(path.clone(), true)];
    let mut rendered = waiting.clone();
    let cover = path.join("image.png");
    rendered[0].folder_cover = Some(cover.clone());
    for listing in [
        lookup(&path, &waiting, &waiting, &[], &rendered, None),
        lookup(&path, &[], &rendered, &waiting, &waiting, None),
        lookup(&path, &[], &waiting, &[], &rendered, None),
    ] {
        assert!(listing.relevant);
        assert_eq!(listing.cover, Some(Some(cover.as_path())));
    }
}

#[test]
fn folder_preview_file_replacing_a_folder_rejects_its_late_results_in_either_panel() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("entry");
    let current = [FileEntry::from_path(path.clone(), false)];
    let mut previous = [FileEntry::from_path(path.clone(), true)];
    previous[0].folder_cover = Some(path.join("cover.png"));
    let selected = Some(&previous[0]);
    for listing in [
        lookup(&path, &current, &previous, &[], &[], selected),
        lookup(&path, &[], &[], &current, &previous, selected),
        lookup(&path, &[], &previous, &current, &[], selected),
    ] {
        assert!(!listing.relevant);
        assert!(listing.cover.flatten().is_none());
    }
}
