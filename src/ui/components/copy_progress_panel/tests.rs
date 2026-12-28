use super::*;
use crate::ui::theme;

#[test]
fn elapsed_duration_formats_seconds_minutes_and_hours() {
    assert_eq!(format_duration(Duration::ZERO), "0 s");
    assert_eq!(format_duration(Duration::from_millis(100)), "< 1 s");
    assert_eq!(format_duration(Duration::from_secs(65)), "1 min 5 s");
    assert_eq!(format_duration(Duration::from_secs(3665)), "1 h 1 min 5 s");
}

#[test]
fn progress_handles_empty_files_rollback_and_completed_empty_trees() {
    assert_eq!(fraction(0, 0, 0, 0, false), 0.0);
    assert_eq!(fraction(0, 0, 1, 2, false), 0.5);
    assert_eq!(fraction(0, 0, 0, 0, true), 1.0);
    assert_eq!(fraction(120, 100, 1, 1, false), 1.0);
}

#[test]
fn verification_rollback_preserves_throughput_of_other_files() {
    use std::sync::atomic::Ordering::Relaxed;
    let runtime = CopyRuntime::default();
    runtime.verify_copies.store(true, Relaxed);
    let job = runtime.start(vec!["source/folder".into()], "target".into());
    let p = &job.operation.progress;
    p.copying.store(true, Relaxed);
    let mut metrics = TransferMetrics::default();
    sample(&job.operation, &mut metrics, Duration::ZERO);
    p.telemetry.transferred.store(100 << 20, Relaxed);
    p.telemetry.read_back.store(50 << 20, Relaxed);
    p.bytes_verified.store(50 << 20, Relaxed);
    sample(&job.operation, &mut metrics, Duration::from_millis(500));
    p.bytes_verified.store(0, Relaxed);
    p.telemetry.rolled_back.store(100 << 20, Relaxed);
    p.telemetry.transferred.store(120 << 20, Relaxed);
    sample(&job.operation, &mut metrics, Duration::from_secs(1));
    assert_eq!(metrics.history, [300., 40.]);
    assert_eq!(
        metrics.remaining(20 << 20, 100 << 20),
        Some(Duration::from_secs(2))
    );
}

#[test]
fn auto_dismiss_removes_only_successful_copy_and_move_results_when_enabled() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    use std::path::PathBuf;
    use std::sync::Arc;

    let runtime = CopyRuntime::default();
    let successful_copy = runtime.start(vec![PathBuf::from("source/copy.txt")], "target".into());
    successful_copy.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });
    let successful_move =
        runtime.start_move(vec![PathBuf::from("source/move.txt")], "target".into());
    successful_move.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });
    let successful_deletion = runtime.start_delete(vec![PathBuf::from("source/delete.txt")], false);
    successful_deletion.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });
    let failed_copy = runtime.start(vec![PathBuf::from("source/failed.txt")], "target".into());
    failed_copy.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: None,
    });
    let cancelled_move =
        runtime.start_move(vec![PathBuf::from("source/cancelled.txt")], "target".into());
    cancelled_move.finish(Outcome {
        kind: OutcomeKind::Cancelled,
        message: None,
    });
    let active_copy = runtime.start(vec![PathBuf::from("source/active.txt")], "target".into());

    let mut jobs = runtime.jobs();
    dismiss_successful_transfers(&runtime, &mut jobs, false, false);
    assert_eq!(jobs.len(), 6);

    dismiss_successful_transfers(&runtime, &mut jobs, true, false);
    assert_eq!(jobs.len(), 4);
    for expected in [
        &successful_deletion.operation,
        &failed_copy.operation,
        &cancelled_move.operation,
        &active_copy.operation,
    ] {
        assert!(jobs
            .iter()
            .any(|(_, operation)| Arc::ptr_eq(operation, expected)));
    }
    assert!(!jobs
        .iter()
        .any(|(_, operation)| Arc::ptr_eq(operation, &successful_copy.operation)));
    assert!(!jobs
        .iter()
        .any(|(_, operation)| Arc::ptr_eq(operation, &successful_move.operation)));
}

#[test]
fn auto_dismiss_removes_only_successful_deletions_when_enabled() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    use std::path::PathBuf;

    let runtime = CopyRuntime::default();
    let successful = runtime.start_delete(vec![PathBuf::from("source/delete.txt")], false);
    successful.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });
    let failed = runtime.start_delete(vec![PathBuf::from("source/failed.txt")], false);
    failed.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: None,
    });
    let copy = runtime.start(vec![PathBuf::from("source/copy.txt")], "target".into());
    copy.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });

    let mut jobs = runtime.jobs();
    dismiss_successful_transfers(&runtime, &mut jobs, false, true);
    assert_eq!(jobs.len(), 2);
    assert!(jobs
        .iter()
        .all(|(_, operation)| !std::sync::Arc::ptr_eq(operation, &successful.operation)));
}

#[test]
fn cards_render_in_application_themes_without_changing_operation_state() {
    use crate::app::navigation_state::ThemeMode;
    use crate::infrastructure::copy_engine::{CopyRuntime, OperationText, Outcome};
    use std::path::PathBuf;
    use std::sync::Arc;
    let runtime = Arc::new(CopyRuntime::default());
    let job = runtime.start(
        vec![PathBuf::from("source/file.txt")],
        PathBuf::from("target"),
    );
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut metrics = TransferMetrics::default();
    for mode in [
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
    ] {
        theme::apply_theme_visuals(&ctx, mode);
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            card(ui, &job.operation, &mut metrics, Default::default(), false);
        });
        assert!(!output.shapes.is_empty());
        assert!(!job.operation.progress.is_cancelled());
    }
    job.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: Some(OperationText::TransferError("Copy error".into())),
    });
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        card(ui, &job.operation, &mut metrics, Default::default(), false);
    });
    assert_eq!(job.operation.outcome().unwrap().kind, OutcomeKind::Failed);
}

#[test]
fn selection_matches_offscreen_files_by_path_and_never_guesses_types_from_suffixes() {
    use crate::domain::file_entry::{FileEntry, IconSize, SyncStatus};
    use crate::domain::icon_area::IconAreas;
    use crate::domain::icon_pack::{IconPack, IconStyle};
    use crate::ui::icon_pack;

    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    icon_pack::remember(
        &ctx,
        IconStyle {
            pack: IconPack::Lucide,
            ..Default::default()
        },
        IconAreas::ALL,
    );
    let paths = [
        "source/file.pdf",
        "source/folder.pdf",
        "other/file.pdf",
        "source/unknown.pdf",
        "source/unknown.png",
    ]
    .map(std::path::PathBuf::from);
    let entries = [1, 2, 0].map(|i| FileEntry {
        path: paths[i].clone(),
        name: paths[i].to_string_lossy().into_owned(),
        is_dir: i == 1,
        size: if i == 2 { 2048 } else { 0 },
        modified: 0,
        created: None,
        folder_cover: None,
        drive_info: None,
        sync_status: SyncStatus::None,
        is_hidden: false,
        recycle_bin: None,
    });
    // Grouped rows span a hidden entry, with a stale row left by a refresh.
    // The hidden file has the same name as the visible file in another folder.
    let grouped = [
        (2, paths[0].clone()),
        (0, paths[1].clone()),
        (1, paths[3].clone()),
    ];
    let entries = std::sync::Arc::new(Vec::from(entries));
    let visible = presentation::visible_entries(&entries, Some((0, 2)), Some(&grouped));
    assert_eq!(visible.len(), 2);
    let snapshot = Snapshot::from_listings(
        &ctx,
        Sources::Drag(paths.to_vec()),
        vec![entries.clone()],
        Default::default(),
    );
    let sizes = crate::app::folder_size_state::FolderSizeState::for_test();
    let selection =
        presentation::Selection::from_listing(&visible, &sizes).with_snapshot(Some(&snapshot));
    let output = ctx.run_ui(egui::RawInput::default(), |ui| {
        presentation::confirmation(ui, "Selection", None, &paths, None, None, selection);
    });
    let labels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| {
            if let egui::Shape::Text(text) = &shape.shape {
                Some((text.galley.job.text.as_str(), text.pos.y))
            } else {
                None
            }
        })
        .collect();
    for (path, size) in paths.iter().zip(["0 B", "—", "2.0 KiB", "—", "—"]) {
        let name = path.to_string_lossy();
        let (_, y) = labels.iter().find(|(label, _)| *label == name).unwrap();
        assert!(
            labels
                .iter()
                .any(|(label, top)| *label == size && (y - top).abs() < 1.),
            "{name}: expected {size} on the same row, got {labels:?}"
        );
    }
    let icons: Vec<_> = ctx
        .tessellate(output.shapes, output.pixels_per_point)
        .iter()
        .filter_map(|s| match &s.primitive {
            egui::epaint::Primitive::Mesh(mesh)
                if mesh.texture_id != egui::TextureId::default() =>
            {
                Some(mesh.texture_id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(icons.len(), 5);
    for (i, entry) in visible.iter().enumerate() {
        let expected =
            icon_pack::file_texture(&ctx, &entry.path, entry.is_dir, IconSize::Small).unwrap();
        assert_eq!(icons[i], expected.id());
    }
    assert_eq!(icons[0], icons[2]);
    assert_eq!(icons[3], icons[4]);
    assert!(!icons[..2].contains(&icons[3]));
    // The single source and the current deletion item share the same policy,
    // even for a directory with a suffix or a path missing from the listing.
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![paths[0].clone()], true);
    for index in [1, 2, 3] {
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            deletion::card(ui, &job.operation, &paths[index..=index], selection, false);
        });
        let textures: Vec<_> = ctx
            .tessellate(output.shapes, output.pixels_per_point)
            .iter()
            .filter_map(|s| match &s.primitive {
                egui::epaint::Primitive::Mesh(mesh)
                    if mesh.texture_id != egui::TextureId::default() =>
                {
                    Some(mesh.texture_id)
                }
                _ => None,
            })
            .collect();
        assert_eq!(textures, [icons[0], icons[index]]);
    }
    icon_pack::remember(&ctx, IconStyle::default(), IconAreas::ALL);
}

#[test]
fn confirmation_and_result_use_the_application_icon_packs_and_themes() {
    use crate::app::navigation_state::ThemeMode;
    use crate::domain::icon_area::IconAreas;
    use crate::domain::icon_pack::{IconPack, IconStyle};
    use crate::infrastructure::copy_engine::Outcome;
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let runtime = CopyRuntime::default();
    let job = runtime.start_move(
        vec!["source/file.txt".into(), "other/file.txt".into()],
        "target".into(),
    );
    job.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });
    for pack in IconPack::ALL {
        crate::ui::icon_pack::remember(
            &ctx,
            IconStyle {
                pack,
                ..Default::default()
            },
            IconAreas::ALL,
        );
        for mode in [
            ThemeMode::Light,
            ThemeMode::Dark,
            ThemeMode::DarkDeep,
            ThemeMode::GitHubDark,
            ThemeMode::SoftGraphite,
            ThemeMode::WarmIvory,
            ThemeMode::System,
        ] {
            theme::apply_theme_visuals(&ctx, mode);
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(480.);
                assert_eq!(
                    presentation::drag_move(
                        ui,
                        &job.operation.sources,
                        None,
                        &job.operation.destination,
                        Default::default()
                    ),
                    (false, false)
                );
                ui.push_id("result", |ui| {
                    assert!(!card(
                        ui,
                        &job.operation,
                        &mut TransferMetrics::default(),
                        Default::default(),
                        false
                    ));
                });
            });
            assert!(!output.shapes.is_empty());
        }
    }
    crate::ui::icon_pack::remember(&ctx, IconStyle::default(), IconAreas::ALL);
}
