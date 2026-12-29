use super::super::folder_budget::Frame;
use super::*;
use std::time::Instant;

const COUNT: usize = 48;

#[test]
#[ignore = "synthetic 512px timing with real workers and headless egui texture submissions"]
fn folder_preview_pipeline_timing() {
    use FolderPreviewStyle::{Classic, Open};
    time_previews(Classic, Open);
    time_previews(Open, Classic);
}

fn time_previews(initial: FolderPreviewStyle, switched: FolderPreviewStyle) {
    let dir = tempfile::tempdir().unwrap();
    let cache = Arc::new(ThumbnailDiskCache::new(dir.path().join("cache")).unwrap());
    let trace = Arc::new(FolderPreviewTraceCounters::default());
    let ctx = egui::Context::default();
    let (requests, results) = spawn_folder_preview_workers(
        &ctx,
        cache,
        Some(Arc::new(FolderComposer::try_new().unwrap())),
        trace.clone(),
    );
    let mut batch = Vec::new();
    for index in 0..COUNT {
        let folder = dir.path().join(format!("folder-{index}"));
        std::fs::create_dir(&folder).unwrap();
        let cover = folder.join("image.png");
        image::RgbImage::from_fn(512, 512, |x, y| {
            image::Rgb([x as u8, y as u8, (x ^ y) as u8 ^ index as u8])
        })
        .save(&cover)
        .unwrap();
        batch.push(FolderPreviewRequest::new(folder, 512, Some(cover)));
    }
    for (style, pass) in [
        (initial, "cold"),
        (initial, "disk"),
        (initial, "ram"),
        (initial, "scroll"),
        (switched, "switch"),
    ] {
        let composing = matches!(pass, "cold" | "switch");
        let scrolling = pass == "scroll";
        let size = if scrolling { 256 } else { 512 };
        if composing {
            let variant = FolderPreviewVariant {
                style,
                ..Default::default()
            };
            crate::ui::folder_appearance::remember(&ctx, variant);
        }
        let start = Instant::now();
        for request in &mut batch {
            request.size_px = size;
            requests.send(request.clone()).unwrap();
        }
        let mut ready = Vec::new();
        let mut completions = 0;
        let mut last_image = Duration::ZERO;
        while completions < COUNT {
            let result = results.recv_timeout(TIMEOUT).unwrap();
            assert_eq!(result.appearance.style, style);
            if result.image.is_some() {
                last_image = start.elapsed();
            }
            assert!(!result.retry_after_source_change);
            completions += usize::from(!result.validation_pending);
            ready.push(result);
        }
        let workers = start.elapsed();
        let expected_composes = if composing { COUNT as u64 } else { 0 };
        assert_eq!(trace.take_snapshot().composes, expected_composes);
        let mut ready = ready.into_iter();
        let mut textures = Vec::new();
        let mut frames = 0;
        let mut next = Vec::new();
        let start = Instant::now();
        while ready.len() > 0 {
            let frame = Frame {
                conservative: true,
                scrolling,
                playing: false,
                burst: false,
                critical: false,
                file_backlog: false,
                spare_uploads: if scrolling { 3 } else { 12 },
                spare_time: Duration::from_millis(6),
            };
            let (uploaded, _) = frame.drain(|| {
                let data = ready.next()?;
                let Some(image) = &data.image else {
                    return Some(false);
                };
                assert_eq!(image.width(), size as usize);
                textures.push(ctx.load_texture(
                    "preview",
                    image.clone(),
                    egui::TextureOptions::LINEAR,
                ));
                let ram = (pass == "disk").then(|| data.cached_preview().unwrap());
                next.push(
                    FolderPreviewRequest::new(data.path, size, data.cover_path)
                        .with_cached_preview(ram),
                );
                Some(true)
            });
            frames += usize::from(uploaded);
        }
        assert_eq!(textures.len(), COUNT);
        eprintln!("style={style:?} pass={pass} items={COUNT} images={last_image:?} workers_and_validation={workers:?} ready_uploads={:?} upload_frames={frames}", start.elapsed());
        batch = next;
    }
    drop(requests);
    assert!(matches!(
        results.recv_timeout(TIMEOUT),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}
