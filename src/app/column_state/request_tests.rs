use super::*;

#[test]
#[ignore = "local I/O benchmark; set MTT_FFMPEG_PATH to a trusted FFmpeg executable"]
fn resolution_visible_timings() {
    use crate::infrastructure::disk_cache::ThumbnailDiskCache;

    let ffmpeg = PathBuf::from(std::env::var_os("MTT_FFMPEG_PATH").unwrap());
    assert!(ffmpeg.is_absolute());
    let mut fixture = Fixture::new();
    let state = &mut fixture.state;
    let ctx = egui::Context::default();
    for ext in ["jpg", "mp4", "mpg"] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(format!("sample.{ext}"));
        let status = std::process::Command::new(&ffmpeg)
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=25",
                "-frames:v",
                if ext == "jpg" { "1" } else { "20" },
            ])
            .arg(&source)
            .status()
            .unwrap();
        assert!(status.success());
        let items: Vec<_> = (0..96)
            .map(|i| {
                let path = dir.path().join(format!("file{i}.{ext}"));
                std::fs::copy(&source, &path).unwrap();
                FileEntry::from_path(path, false)
            })
            .collect();
        for pass in 0..6 {
            let storage = tempfile::tempdir().unwrap();
            let disk = ThumbnailDiskCache::new(storage.path().to_owned()).unwrap();
            state.media = media::Cache::with_disk(Arc::new(disk));
            state.set_display_source(0, Some((pass, dir.path())));
            let jump = pass >= 3;
            if jump {
                state.request_dimensions(&ctx, items[..32].iter());
            }
            let start = Instant::now();
            state.request_dimensions(&ctx, items[64..].iter());
            let mut first = None;
            loop {
                let ready = items[64..]
                    .iter()
                    .filter(|item| state.cached_dimensions(item) == Some([320, 180]))
                    .count();
                if ready > 0 {
                    first.get_or_insert_with(|| start.elapsed());
                }
                if ready == 32 {
                    eprintln!(
                        "{ext} {pass}: jump={jump}, first {first:?}, {ready}/32 in {:?}",
                        start.elapsed()
                    );
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "{ext}: {ready}/32"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            state.media.shutdown();
        }
    }
}

#[test]
fn media_cells_share_the_gallery_read_without_queueing_shell_properties() {
    use crate::domain::list_columns::MediaColumn;
    let mut fixture = Fixture::new();
    let ctx = egui::Context::default();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.png");
    image::RgbImage::new(81, 72).save(&path).unwrap();
    let item = FileEntry::from_path(path, false);
    fixture.state.set_display_source(0, Some((1, dir.path())));
    let obsolete = fixture.state.media.gallery_reader(&item);
    fixture.state.invalidate_dimensions(&item.path);
    assert_eq!(obsolete(), Some([81, 72]));
    assert_eq!(fixture.state.cached_dimensions(&item), None);
    assert_eq!(fixture.state.media_revision, 1);
    let revision = fixture.state.content_revision;
    assert_eq!(fixture.state.media.gallery_reader(&item)(), Some([81, 72]));
    fixture
        .state
        .request_dimensions(&ctx, std::iter::once(&item));
    fixture.state.poll();
    assert!(fixture.state.content_revision > revision);
    let size = fixture.state.cached_dimensions(&item).unwrap();
    assert_eq!(MediaColumn::Resolution.text(size), "81 × 72");
    assert_eq!(MediaColumn::Width.text(size), "81");
    assert_eq!(MediaColumn::Height.text(size), "72");
    assert!(fixture.requests.is_empty());
}

#[test]
fn enabled_properties_are_queued_once_in_a_single_file_request() {
    let mut fixture = Fixture::new();
    let item = FileEntry::from_path("file.txt".into(), false);
    let properties = [
        PropertyId { fmtid: 1, pid: 1 },
        PropertyId { fmtid: 2, pid: 2 },
    ];
    let ctx = egui::Context::default();
    fixture.state.request_values(
        &ctx,
        &item,
        1,
        [properties[0], properties[1], properties[0]],
    );
    let request = fixture.requests.try_recv().unwrap();
    assert_eq!(
        request
            .keys
            .iter()
            .map(|key| key.property)
            .collect::<Vec<_>>(),
        properties
    );
    assert_eq!(fixture.state.pending.len(), 2);
    for property in properties {
        assert_eq!(fixture.state.value(&ctx, &item, 1, property), "");
    }
    assert!(fixture.requests.is_empty());
}

#[test]
fn batching_skips_known_creation_dates_and_already_cached_properties() {
    let mut fixture = Fixture::new();
    let mut item = FileEntry::from_path("file.txt".into(), false);
    item.created = Some(1_770_638_400);
    let cached = key(&item, 1);
    fixture.state.values.put(
        cached.clone(),
        CachedValue::new(
            Some(PropertyDisplayValue::Text("value".into())),
            Instant::now(),
        ),
    );
    let missing = PropertyId { fmtid: 2, pid: 3 };
    fixture.state.request_values(
        &egui::Context::default(),
        &item,
        1,
        [column_properties::DATE_CREATED, cached.property, missing],
    );
    let request = fixture.requests.try_recv().unwrap();
    assert_eq!(request.keys.len(), 1);
    assert_eq!(request.keys[0].property, missing);
    assert_eq!(fixture.state.pending.len(), 1);
}

#[test]
fn a_full_file_queue_does_not_leave_unqueued_cells_pending() {
    let mut fixture = Fixture::new();
    let ctx = egui::Context::default();
    let property = PropertyId { fmtid: 1, pid: 1 };
    for name in ["first.txt", "second.txt"] {
        let item = FileEntry::from_path(name.into(), false);
        fixture.state.request_values(&ctx, &item, 1, [property]);
    }
    let item = FileEntry::from_path("third.txt".into(), false);
    fixture.state.request_values(&ctx, &item, 1, [property]);
    assert!(!fixture
        .state
        .pending
        .contains_key(&ValueKey::new(&item, 1, property)));
    fixture.requests.try_recv().unwrap();
    fixture.state.request_values(&ctx, &item, 1, [property]);
    assert!(fixture
        .state
        .pending
        .contains_key(&ValueKey::new(&item, 1, property)));
}

#[test]
fn file_batches_preserve_deferred_backoff_without_delaying_other_properties() {
    let mut fixture = Fixture::new();
    let item = FileEntry::from_path("file.txt".into(), false);
    let deferred = key(&item, 1);
    fixture
        .state
        .values
        .put(deferred.clone(), CachedValue::new(None, Instant::now()));
    let other = PropertyId { fmtid: 2, pid: 2 };
    fixture.state.request_values(
        &egui::Context::default(),
        &item,
        1,
        [deferred.property, other],
    );
    let request = fixture.requests.try_recv().unwrap();
    assert_eq!(request.keys.len(), 1);
    assert_eq!(request.keys[0].property, other);
}

#[test]
fn navigation_cancels_only_the_changed_pane_and_releases_its_pending_cells() {
    let mut fixture = Fixture::new();
    let ctx = egui::Context::default();
    let first = FileEntry::from_path(r"C:\Example\first.txt".into(), false);
    let second = FileEntry::from_path(r"D:\Example\second.txt".into(), false);
    let property = key(&first, 1).property;
    fixture
        .state
        .set_display_source(0, Some((1, std::path::Path::new(r"C:\Example"))));
    fixture.state.request_values(&ctx, &first, 1, [property]);
    let left = fixture.requests.try_recv().unwrap();
    fixture
        .state
        .set_display_source(1, Some((1, std::path::Path::new(r"D:\Example"))));
    fixture.state.request_values(&ctx, &second, 1, [property]);
    let right = fixture.requests.try_recv().unwrap();
    fixture
        .state
        .set_display_source(0, Some((2, std::path::Path::new(r"C:\Other"))));
    assert!(left.cancelled.load(Ordering::Acquire));
    assert!(!right.cancelled.load(Ordering::Acquire));
    assert_eq!(fixture.state.pending.len(), 1);
    assert!(fixture
        .state
        .pending
        .contains_key(&ValueKey::new(&second, 1, property)));
}

#[test]
fn unchanged_navigation_preserves_in_flight_requests_and_deduplication() {
    let mut fixture = Fixture::new();
    let ctx = egui::Context::default();
    let item = FileEntry::from_path("file.txt".into(), false);
    let property = key(&item, 1).property;
    for _ in 0..2 {
        fixture
            .state
            .set_display_source(0, Some((1, std::path::Path::new(r"C:\Example"))));
        fixture.state.request_values(&ctx, &item, 1, [property]);
    }
    let request = fixture.requests.try_recv().unwrap();
    assert!(!request.cancelled.load(Ordering::Acquire));
    assert!(fixture.requests.is_empty());
}
