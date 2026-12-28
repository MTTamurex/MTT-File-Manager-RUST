use super::*;
use crate::ui::components::copy_progress_panel::card_with_paths;

#[test]
fn transfer_details_fit_the_active_rows_and_keep_the_window_width_stable() {
    use std::sync::atomic::Ordering::Relaxed;
    for scale in [1.0, 2.0] {
        let ctx = context_with_icon_font();
        crate::ui::interface_scale::apply(&ctx, scale);
        let runtime = CopyRuntime::default();
        let job = runtime.start(
            vec![PathBuf::from("source/file.bin")],
            PathBuf::from("target"),
        );
        let progress = &job.operation.progress;
        progress.copying.store(true, Relaxed);
        progress.total_bytes.store(1024, Relaxed);
        let mut panel = CopyPanelState::default();
        let size = egui::vec2(1200., 1000.);
        for _ in 0..6 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let compact = draw(&ctx, &runtime, &mut panel, size);
        let more = compact
            .iter()
            .find(|text| text.value == t!("operation_ui.more"))
            .unwrap();
        click(&ctx, &runtime, &mut panel, size, more.rect.center());
        let mut draw_paths = |paths: &[PathBuf]| {
            let mut texts = Vec::new();
            for frame in 0..8 {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |ui| {
                        show_with(
                            ui.ctx(),
                            &runtime.jobs(),
                            &mut panel,
                            false,
                            |ui, operation, metrics, reveal| {
                                card_with_paths(
                                    ui,
                                    operation,
                                    metrics,
                                    paths,
                                    Default::default(),
                                    reveal,
                                )
                            },
                        );
                    },
                );
                if frame == 7 {
                    for shape in output.shapes {
                        collect(&shape.shape, shape.clip_rect, &mut texts);
                    }
                }
            }
            let find = |label: &str| texts.iter().find(|text| text.value == label);
            let title = find(&t!("copy_engine.active_files"));
            assert_eq!(title.is_some(), !paths.is_empty());
            if let Some(title) = title {
                let mut last = title.rect;
                for path in paths.iter().take(3) {
                    let name = path.file_name().unwrap().to_string_lossy();
                    let row = find(&name).unwrap();
                    assert!(row.rect.top() >= last.bottom());
                    last = row.rect;
                }
                if paths.len() <= 3 {
                    for key in ["copy_engine.elapsed", "operation_ui.data"] {
                        let stat = find(&t!(key)).unwrap();
                        let gap = stat.rect.top() - last.bottom();
                        assert!((0.0..=14.0).contains(&gap), "{key}: gap={gap} at {scale}x");
                    }
                }
            }
            ctx.memory(|memory| memory.area_rect(egui::Id::new(WINDOW_ID)))
                .unwrap()
                .size()
        };
        let single = draw_paths(&["source/a.bin".into()]);
        let long = PathBuf::from(format!("source/{}.bin", "long-file-name-".repeat(30)));
        let paths = [
            long,
            "source/b.bin".into(),
            "source/c.bin".into(),
            "source/d.bin".into(),
        ];
        let mut previous = single;
        for count in 2..=4 {
            let size = draw_paths(&paths[..count]);
            assert!((size.x - single.x).abs() <= 1.0);
            assert!(size.y > previous.y);
            previous = size;
        }
        assert!((draw_paths(&paths[..1]) - single).length() <= 1.0);
        assert!(draw_paths(&[]).y < single.y);
    }
}

#[test]
fn changing_title_preserves_window_identity_and_user_width_without_duplicate_stats() {
    use crate::ui::components::copy_progress_panel::summary::Summary;
    use std::sync::atomic::Ordering;
    for (scale, size) in [
        (1.0, egui::vec2(1200.0, 1000.0)),
        (2.0, egui::vec2(1200.0, 1000.0)),
        (2.0, egui::vec2(600.0, 1000.0)),
    ] {
        let ctx = context_with_icon_font();
        crate::ui::interface_scale::apply(&ctx, scale);
        // Seed a width different from the default, as retained after resizing.
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ui| {
                egui::Window::new("Geometry fixture")
                    .id(egui::Id::new(WINDOW_ID))
                    .default_pos(egui::pos2(20.0, 70.0))
                    .default_width(560.0)
                    .show(ui.ctx(), |ui| {
                        ui.allocate_space(egui::vec2(540.0, 1.0));
                    });
            },
        );
        let runtime = CopyRuntime::default();
        let job = runtime.start(
            vec![PathBuf::from("source/file.bin")],
            PathBuf::from("target"),
        );
        let progress = &job.operation.progress;
        progress.copying.store(true, Ordering::Relaxed);
        progress.total_bytes.store(100, Ordering::Relaxed);
        progress.total_files.store(72, Ordering::Relaxed);
        let mut panel = CopyPanelState::default();
        let id = runtime.jobs()[0].0;
        panel.metrics.entry(id).or_default().speed = 185.0 * 1_048_576.0;
        for _ in 0..8 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let initial = ctx
            .memory(|memory| memory.area_rect(egui::Id::new(WINDOW_ID)))
            .unwrap();
        assert!(initial.width() > 520.0, "Retained user width was reset");
        progress.bytes_copied.store(42, Ordering::Relaxed);
        progress.files_copied.store(18, Ordering::Relaxed);
        for _ in 0..4 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let texts = draw(&ctx, &runtime, &mut panel, size);
        let expected = Summary::from_jobs(&runtime.jobs(), &panel).unwrap().label();
        assert!(expected.starts_with("42%"));
        let title = texts
            .iter()
            .find(|text| text.value == t!("copy_engine.copying"))
            .unwrap();
        assert!(title.clip.contains_rect(title.rect));
        for value in [
            "185.0 MiB/s",
            "42%",
            &t!("operation_ui.files", done = 18, total = 72),
        ] {
            assert_eq!(texts.iter().filter(|text| text.value == value).count(), 1);
        }
        let updated = ctx
            .memory(|memory| memory.area_rect(egui::Id::new(WINDOW_ID)))
            .unwrap();
        assert!((updated.min - initial.min).length() <= 1.0);
        assert!((updated.size() - initial.size()).length() <= 1.0);
        progress.total_bytes.store(u64::MAX, Ordering::Relaxed);
        progress.bytes_copied.store(u64::MAX / 2, Ordering::Relaxed);
        progress.total_files.store(usize::MAX, Ordering::Relaxed);
        progress
            .files_copied
            .store(usize::MAX / 2, Ordering::Relaxed);
        for _ in 0..4 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let large = ctx
            .memory(|memory| memory.area_rect(egui::Id::new(WINDOW_ID)))
            .unwrap();
        assert!(
            (large.size() - initial.size()).length() <= 1.0,
            "Large counters changed the window size: {initial:?} -> {large:?}"
        );
    }
}
