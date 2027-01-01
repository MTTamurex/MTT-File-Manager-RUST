use super::*;
use crate::application::grouping::columns::{missing, ColumnGroups};
use crate::application::grouping::GroupKey;
use crate::domain::list_columns::{ColumnId, MediaColumn};

fn cache_at(path: &Path) -> Cache {
    let disk = ThumbnailDiskCache::new(path.to_owned()).unwrap();
    assert!(disk.is_on_primary_path());
    Cache::with_disk(Arc::new(disk))
}

fn stored(cache: &Cache, file: &FileEntry) -> Option<[u32; 2]> {
    let key = Key::new(&file.path, file.into()).unwrap();
    cache.0.disk.as_ref().unwrap().lookup(vec![key])[0]
}

fn queue(cache: &Cache, file: &FileEntry) -> Option<Arc<Load>> {
    cache.request(file, &Default::default(), &mut Vec::new())
}

fn read(cache: &Cache, item: &FileEntry) -> (Option<[u32; 2]>, bool) {
    let listing = cache
        .scan(std::slice::from_ref(item), &Default::default(), |_| {})
        .unwrap();
    let size = match listing.cells[0] {
        Cell::Size(size) => Some(size),
        Cell::Missing => None,
        Cell::Pending => panic!("completed listing still has a pending file"),
    };
    (size, listing.deferred)
}

#[test]
fn a_late_local_badge_retries_missing_dimensions_for_the_same_file_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut item = FileEntry::from_path(dir.path().join("image.png"), false);
    let cache = Cache::default();
    assert_eq!(read(&cache, &item), (None, false));
    image::RgbImage::new(17, 23).save(&item.path).unwrap();
    item.sync_status = SyncStatus::Pinned;
    assert_eq!(read(&cache, &item), (Some([17, 23]), false));
}

#[test]
fn gallery_persists_pixels_for_anamorphic_video_and_ignores_invalidated_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.m2v");
    // 720 x 480 encoded pixels, 16:9 display aspect.
    std::fs::write(
        &path,
        b"\0\0\x01\xb3\x2d\x01\xe0\x33\xff\xff\xe0\x18\0\0\x01\xb5\x14\x8a\0\x01\0\0",
    )
    .unwrap();
    let file = FileEntry::from_path(path, false);
    let cache = cache_at(dir.path());
    let obsolete = cache.gallery_reader(&file);
    assert!(cache.invalidate(&file.path));
    assert_eq!(obsolete(), Some([16, 9]));
    assert_eq!(stored(&cache, &file), None);
    let queued = queue(&cache, &file).unwrap();
    assert_eq!(cache.gallery_reader(&file)(), Some([16, 9]));
    assert_eq!(cache.peek(&file), Some([720, 480]));
    let _writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&file.path)
        .unwrap();
    cache.run_queued(queued);
    assert_eq!(read(&cache, &file), (Some([720, 480]), false));
    cache.shutdown();
    drop(cache);

    let reopened = cache_at(dir.path());
    reopened.run_queued(queue(&reopened, &file).unwrap());
    assert_eq!(reopened.peek(&file), Some([720, 480]));
}

#[test]
fn a_failed_gallery_read_does_not_cache_a_missing_resolution() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.png");
    image::RgbImage::new(37, 23).save(&path).unwrap();
    let file = FileEntry::from_path(path, false);
    let cache = Cache::default();
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&file.path)
        .unwrap();
    assert_eq!(cache.gallery_reader(&file)(), None);
    drop(writer);
    cache.run_queued(queue(&cache, &file).unwrap());
    assert_eq!(cache.peek(&file), Some([37, 23]));
}

#[test]
fn gallery_can_fill_a_deferred_column_before_the_retry_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.png");
    image::RgbImage::new(39, 18).save(&path).unwrap();
    let file = FileEntry::from_path(path, false);
    let cache = cache_at(dir.path());
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&file.path)
        .unwrap();
    assert_eq!(read(&cache, &file), (None, true));
    drop(writer);
    assert_eq!(cache.gallery_reader(&file)(), Some([39, 18]));
    assert_eq!(cache.peek(&file), Some([39, 18]));
    assert_eq!(stored(&cache, &file), Some([39, 18]));
}

#[test]
fn cache_skips_cloud_only_files_and_defers_reads_during_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    image::RgbImage::new(37, 21).save(&path).unwrap();
    let mut item = FileEntry::from_path(path, false);
    let cache = Cache::default();
    item.sync_status = SyncStatus::CloudOnly;
    assert!(queue(&cache, &item).is_none());
    assert_eq!(read(&cache, &item), (None, false));
    assert!(!cache.take_changes());
    item.sync_status = SyncStatus::LocallyAvailable;
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&item.path)
        .unwrap();
    assert_eq!(read(&cache, &item), (None, true));
    drop(writer);
    assert!(cache.invalidate(&item.path));
    assert_eq!(read(&cache, &item), (Some([37, 21]), false));
    assert!(cache.take_changes());
    assert_eq!(read(&cache.clone(), &item), (Some([37, 21]), false));
    assert!(!cache.take_changes());
    item.created = Some(item.created.unwrap_or_default() + 1);
    assert_eq!(cache.peek(&item), None);
    assert_eq!(read(&cache, &item), (Some([37, 21]), false));
    assert!(cache.take_changes());
}

#[test]
fn fresh_cache_reuses_original_dimensions_and_checks_the_complete_file_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    image::RgbImage::new(650, 123).save(&path).unwrap();
    let mut file = FileEntry::from_path(path, false);
    let cache = cache_at(dir.path());
    let listing = cache
        .scan(std::slice::from_ref(&file), &AtomicBool::new(false), |_| {})
        .unwrap();
    assert!(matches!(listing.cells[0], Cell::Size([650, 123])));
    // No lookup or other implicit flush between the last read and exit.
    cache.shutdown();
    drop(cache);

    let reopened = cache_at(dir.path());
    assert_eq!(stored(&reopened, &file), Some([650, 123]));
    for change in 0..3 {
        let mut different = file.clone();
        match change {
            0 => different.modified += 1,
            1 => different.size += 1,
            _ => different.created = None,
        }
        assert_eq!(stored(&reopened, &different), None);
    }
    // The normal probe would defer while a writer has this file open.
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&file.path)
        .unwrap();
    file.sync_status = SyncStatus::CloudOnly;
    assert!(queue(&reopened, &file).is_none());
    let scan = |file: &FileEntry| {
        reopened
            .scan(std::slice::from_ref(file), &AtomicBool::new(false), |_| {})
            .unwrap()
    };
    assert!(matches!(scan(&file).cells[0], Cell::Missing));
    file.sync_status = SyncStatus::None;
    assert!(matches!(scan(&file).cells[0], Cell::Size([650, 123])));
    assert_eq!(reopened.peek(&file), Some([650, 123]));
    assert!(reopened.invalidate(&file.path));
    assert!(scan(&file).deferred);
    assert_eq!(stored(&reopened, &file), None);
    drop(writer);
}

#[test]
fn a_disconnected_database_does_not_prevent_loading_and_sharing_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    image::RgbImage::new(37, 42).save(&path).unwrap();
    let file = FileEntry::from_path(path, false);
    let cache = cache_at(dir.path());
    cache.shutdown();
    let result = cache
        .scan(std::slice::from_ref(&file), &Default::default(), |_| {})
        .unwrap();
    assert!(matches!(result.cells[0], Cell::Size([37, 42])));
    assert_eq!(cache.peek(&file), Some([37, 42]));
    assert!(queue(&cache, &file).is_none());
}

#[test]
fn readers_share_one_slot_and_a_late_batch_cannot_overwrite_a_new_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    image::RgbImage::new(31, 47).save(&path).unwrap();
    let file = FileEntry::from_path(path, false);
    let cache = cache_at(dir.path());
    let queued = queue(&cache, &file).unwrap();
    let first = Cache::entry(&mut cache.entries().lock(), &file)
        .result
        .clone();
    assert!(Arc::ptr_eq(&queued.result, &first));
    assert!(cache.invalidate(&file.path));
    let mut replacement = file.clone();
    replacement.modified += 1;
    cache.run_queued(queue(&cache, &replacement).unwrap());
    cache.run_queued(queued);
    assert_eq!(cache.peek(&file), None);
    assert_eq!(cache.peek(&replacement), Some([31, 47]));
    assert_eq!(stored(&cache, &file), None);
    assert_eq!(stored(&cache, &replacement), Some([31, 47]));
}

#[test]
fn invalidated_or_deferred_display_loads_never_repopulate_the_disk_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    image::RgbImage::new(29, 41).save(&path).unwrap();
    let file = FileEntry::from_path(path, false);
    let cache = cache_at(dir.path());
    let request = || queue(&cache, &file).unwrap();
    let obsolete = request();
    assert!(cache.invalidate(&file.path));
    cache.run_queued(obsolete);
    assert_eq!(stored(&cache, &file), None);
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .open(&file.path)
        .unwrap();
    cache.run_queued(request());
    assert_eq!(stored(&cache, &file), None);
    drop(writer);
    cache.invalidate(&file.path);
    cache.run_queued(request());
    assert_eq!(stored(&cache, &file), Some([29, 41]));
    let other = cache_at(dir.path());
    other.run_queued(queue(&other, &file).unwrap());
    assert_eq!(other.peek(&file), Some([29, 41]));
}

#[test]
fn a_cancelled_listing_does_not_start_any_reads() {
    let cache = Cache::default();
    let file = FileEntry::from_path("file.jpg".into(), false);
    assert!(cache
        .scan(&[file], &AtomicBool::new(true), |_| panic!())
        .is_none());
    assert!(cache.0.entries.get().is_none());
}

#[test]
fn pending_rows_stay_visible_and_distinct_from_missing_values_in_both_directions() {
    let column = ColumnId::Media(MediaColumn::Resolution);
    let items =
        ["pending.png", "file.txt", "ready.png"].map(|p| FileEntry::from_path(p.into(), false));
    let mut groups = ColumnGroups {
        partial: true,
        ..Default::default()
    };
    let ready = GroupKey::Column {
        column,
        identity: "10 × 20".into(),
        label: "10 × 20".into(),
    };
    groups
        .assignments
        .insert(items[1].path.clone(), missing(column));
    groups
        .assignments
        .insert(items[2].path.clone(), ready.clone());
    for descending in [true, false] {
        let projection = groups.project(&items, column, descending);
        assert_eq!(projection.item_count(), items.len());
        assert_eq!(projection.sections[0].key, ready);
        assert_eq!(projection.sections[1].key, missing(column));
        assert_eq!(projection.sections[2].item_indices.as_ref(), [0]);
        assert_ne!(projection.sections[2].key, missing(column));
    }
    groups.partial = false;
    groups.assignments.remove(&items[1].path);
    let projection = groups.project(&items, column, true);
    assert_eq!(projection.sections.len(), 2);
    assert_eq!(projection.sections[1].item_indices.as_ref(), [0, 1]);
}

#[test]
#[ignore = "large synthetic SQLite listing, with more files than fit in the memory cache"]
fn large_resolution_listing_timings() {
    use crate::app::column_state::{grouping_worker, rank_order, sorting_worker};
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_at(dir.path());
    let store = cache.0.disk.as_ref().unwrap();
    let mut file = FileEntry::from_path(dir.path().join("file.png"), false);
    file.size = 1024;
    file.modified = 100;
    let mut files = Vec::new();
    for i in 0..50_000 {
        file.name = format!("file{i}.png");
        file.path = dir.path().join(&file.name);
        let size = [1920 + (i % 12), 1080];
        store.save(Key::new(&file.path, (&file).into()).unwrap(), size);
        if i % 512 == 0 {
            assert_eq!(stored(&cache, &file), Some(size));
        }
        files.push(file.clone());
    }
    cache.shutdown();
    let media = cache_at(dir.path());
    let items = Arc::new(files);
    let column = ColumnId::Media(MediaColumn::Resolution);
    let sort = sorting_worker::SortRequest {
        signature: 1,
        items: items.clone(),
        column,
        media: media.clone(),
        descending: false,
        folders: crate::domain::file_entry::FoldersPosition::First,
        tags: Default::default(),
        definitions: Default::default(),
        cancelled: Default::default(),
        ctx: Default::default(),
    };
    let start = Instant::now();
    let sorted = sorting_worker::run_with_progress(&sort, |result| {
        assert!(result.partial && result.missing_column.is_none());
        eprintln!("partial order: {:?}", start.elapsed());
    })
    .unwrap();
    assert!(!sorted.partial && sorted.missing_column.is_none());
    eprintln!("complete order: {:?}", start.elapsed());
    let mut visible = items.as_ref().clone();
    let start = Instant::now();
    rank_order::apply(&mut visible, &sorted.ranks);
    eprintln!("apply: {:?}", start.elapsed());
    let group = grouping_worker::GroupRequest {
        signature: 1,
        items: items.clone(),
        column,
        media,
        tags: Default::default(),
        definitions: Default::default(),
        cancelled: Default::default(),
        ctx: Default::default(),
    };
    let start = Instant::now();
    let groups = grouping_worker::run_with_progress(&group, |groups| {
        assert!(groups.partial && groups.missing_column.is_none());
        eprintln!("partial groups: {:?}", start.elapsed());
    })
    .unwrap();
    assert_eq!(groups.assignments.len(), items.len());
    eprintln!("complete groups: {:?}", start.elapsed());
    let start = Instant::now();
    let projection = groups.project(&visible, column, false);
    assert_eq!(projection.sections.len(), 12);
    assert_eq!(projection.item_count(), items.len());
    eprintln!("project: {:?}", start.elapsed());
}
