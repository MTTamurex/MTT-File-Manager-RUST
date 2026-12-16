use super::*;

#[test]
fn move_window_uses_move_status_and_only_warns_after_processing() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    for scale in [1.0, 2.0] {
        let ctx = context_with_icon_font();
        crate::ui::interface_scale::apply(&ctx, scale);
        let runtime = CopyRuntime::default();
        let job = runtime.start_move(
            vec![PathBuf::from("source/file.txt")],
            PathBuf::from("target"),
        );
        let mut panel = CopyPanelState::default();
        let size = egui::vec2(1200.0, 1000.0);
        for _ in 0..8 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let texts = draw(&ctx, &runtime, &mut panel, size);
        assert!(texts
            .iter()
            .any(|text| text.value == t!("move_engine.preparing")));
        job.operation
            .progress
            .copying
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let texts = draw(&ctx, &runtime, &mut panel, size);
        assert!(texts
            .iter()
            .any(|text| text.value == t!("move_engine.moving")));
        assert!(!texts
            .iter()
            .any(|text| text.value == t!("copy_engine.copying")));
        let message = t!("move_engine.cancelled").to_string();
        job.finish(Outcome {
            kind: OutcomeKind::Cancelled,
            message: None,
        });
        let texts = draw(&ctx, &runtime, &mut panel, size);
        assert!(texts
            .iter()
            .any(|text| text.value == t!("move_engine.cancelled_title")));
        assert!(!texts.iter().any(|text| text.value == message));
        job.operation
            .progress
            .files_moved
            .store(1, std::sync::atomic::Ordering::Relaxed);
        let texts = draw(&ctx, &runtime, &mut panel, size);
        assert!(texts.iter().any(|text| text.value == message));
        assert!(texts
            .iter()
            .any(|text| text.value == t!("operation_ui.moved", count = 1)));
    }
}

#[test]
fn expanding_details_uses_real_transfer_history_and_never_changes_control_state() {
    use std::sync::atomic::Ordering::Relaxed;
    for moving in [false, true] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let sources = vec![PathBuf::from("source/file.bin")];
        let job = if moving {
            runtime.start_move(sources, "target".into())
        } else {
            runtime.start(sources, "target".into())
        };
        let p = &job.operation.progress;
        p.copying.store(true, Relaxed);
        p.total_bytes.store(20 << 20, Relaxed);
        p.bytes_copied.store(10 << 20, Relaxed);
        if moving {
            p.telemetry.renamed.store(10 << 20, Relaxed);
        }
        let mut panel = CopyPanelState::default();
        let id = runtime.jobs()[0].0;
        let metrics = panel.metrics.entry(id).or_default();
        metrics.speed = 2. * 1_048_576.;
        metrics.history.extend([1., 2.]);
        let size = egui::vec2(920., 840.);
        for _ in 0..6 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let compact = draw(&ctx, &runtime, &mut panel, size);
        assert!(!compact.iter().any(|t| t.value.contains("2.00 MiB/s")));
        let more = compact
            .iter()
            .find(|text| text.value == t!("operation_ui.more"))
            .unwrap();
        click(&ctx, &runtime, &mut panel, size, more.rect.center());
        for _ in 0..5 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let expanded = draw(&ctx, &runtime, &mut panel, size);
        assert_eq!(
            expanded
                .iter()
                .any(|text| text.value.contains("2.00 MiB/s")),
            !moving
        );
        assert_eq!(
            expanded
                .iter()
                .any(|text| text.value == t!("operation_ui.data")),
            !moving
        );
        let other = runtime.start(vec!["source/other.txt".into()], "target".into());
        let grouped = draw(&ctx, &runtime, &mut panel, size);
        assert_eq!(
            grouped
                .iter()
                .filter(|text| text.value == t!("operation_ui.less"))
                .count(),
            1
        );
        other.operation.close();
        for _ in 0..5 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let expanded = draw(&ctx, &runtime, &mut panel, size);
        let less = expanded
            .iter()
            .find(|text| text.value == t!("operation_ui.less"))
            .unwrap();
        click(&ctx, &runtime, &mut panel, size, less.rect.center());
        assert!(draw(&ctx, &runtime, &mut panel, size)
            .iter()
            .any(|text| text.value == t!("operation_ui.more")));
        assert_eq!(panel.metrics[&id].history.len(), 2);
        assert!(!p.is_cancelled());
        assert_eq!(p.pause_state(), mtt_copy_engine::PauseState::Running);
    }
}

#[test]
fn failed_move_attempt_preserves_live_metrics_and_only_reports_published_bytes() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    use std::sync::atomic::Ordering::Relaxed;
    let ctx = context_with_icon_font();
    let size = egui::vec2(1100., 1000.);
    let runtime = CopyRuntime::default();
    runtime.verify_copies.store(true, Relaxed);
    let job = runtime.start_move(vec!["source/folder".into()], "target".into());
    let p = &job.operation.progress;
    p.copying.store(true, Relaxed);
    p.total_bytes.store(100 << 20, Relaxed);
    p.bytes_copied.store(30 << 20, Relaxed);
    p.bytes_verified.store(30 << 20, Relaxed);
    p.telemetry.transferred.store(50 << 20, Relaxed);
    p.telemetry.rolled_back.store(20 << 20, Relaxed);
    let mut panel = CopyPanelState::default();
    let metrics = panel.metrics.entry(runtime.jobs()[0].0).or_default();
    metrics.speed = 2. * 1_048_576.;
    metrics.history.extend([1., 2.]);
    for _ in 0..6 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    let compact = draw(&ctx, &runtime, &mut panel, size);
    let more = compact
        .iter()
        .find(|t| t.value == t!("operation_ui.more"))
        .unwrap();
    click(&ctx, &runtime, &mut panel, size, more.rect.center());
    for _ in 0..6 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    let expanded = draw(&ctx, &runtime, &mut panel, size);
    for label in ["30%", "2.0 MiB/s", "0 – 2.00 MiB/s", "30.0 MiB / 100.0 MiB"] {
        assert!(
            expanded.iter().any(|t| t.value == label),
            "Missing: {label}"
        );
    }
    assert!(expanded
        .iter()
        .any(|t| t.value == t!("copy_engine.verification_on")));
    assert!(expanded
        .iter()
        .any(|t| t.value.starts_with(t!("copy_engine.remaining").as_ref())));
    // A 40 MiB rename advances both passes without increasing the 30 MiB
    // actually transferred, even though another 20 MiB were rolled back.
    p.bytes_copied.store(70 << 20, Relaxed);
    p.telemetry.renamed.store(40 << 20, Relaxed);
    let mixed = draw(&ctx, &runtime, &mut panel, size);
    assert!(mixed.iter().any(|t| t.value == "70%"));
    assert!(mixed.iter().any(|t| t.value == "30.0 MiB"));
    assert!(!mixed
        .iter()
        .any(|t| t.value.starts_with(t!("copy_engine.remaining").as_ref())));
    job.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: None,
    });
    let result = draw(&ctx, &runtime, &mut panel, size);
    assert!(result.iter().any(|t| t.value == "30.0 MiB"));
    assert!(!result
        .iter()
        .any(|t| t.value.contains("MiB/s") || t.value.contains("50.0 MiB")));
}

#[test]
fn operation_actions_are_right_aligned_visible_and_still_work() {
    for scale in [1.0, 2.0] {
        for size in [egui::vec2(1200.0, 1000.0), egui::vec2(600.0, 1000.0)] {
            for deletion in [false, true] {
                let ctx = context_with_icon_font();
                crate::ui::interface_scale::apply(&ctx, scale);
                let runtime = CopyRuntime::default();
                let paths = vec![PathBuf::from("source/file.txt")];
                let job = if deletion {
                    runtime.start_delete(paths, false)
                } else {
                    runtime.start(paths, PathBuf::from("target"))
                };
                let mut panel = CopyPanelState::default();
                for _ in 0..8 {
                    draw(&ctx, &runtime, &mut panel, size);
                }
                let texts = draw(&ctx, &runtime, &mut panel, size);
                let window = ctx
                    .memory(|memory| memory.area_rect(egui::Id::new(WINDOW_ID)))
                    .unwrap();
                let cancel = texts
                    .iter()
                    .find(|text| text.value == t!("copy_engine.cancel"))
                    .unwrap();
                assert!(cancel.clip.contains_rect(cancel.rect));
                assert!(ctx.viewport_rect().contains_rect(cancel.rect));
                assert!(
                    window.right() - cancel.rect.right() < 35.0,
                    "Cancel must be at the right edge: {:?}, {window:?}",
                    cancel.rect
                );
                if !deletion {
                    let pause = texts
                        .iter()
                        .find(|text| text.value == t!("copy_engine.pause"))
                        .unwrap();
                    assert!(pause.clip.contains_rect(pause.rect));
                    assert!(pause.rect.right() < cancel.rect.left());
                    assert!((pause.rect.center().y - cancel.rect.center().y).abs() < 1.0);
                    click(&ctx, &runtime, &mut panel, size, pause.rect.center());
                    assert_ne!(
                        job.operation.progress.pause_state(),
                        mtt_copy_engine::PauseState::Running
                    );
                    let texts = draw(&ctx, &runtime, &mut panel, size);
                    let resume = texts
                        .iter()
                        .find(|text| text.value == t!("copy_engine.resume"))
                        .unwrap();
                    click(&ctx, &runtime, &mut panel, size, resume.rect.center());
                    assert_eq!(
                        job.operation.progress.pause_state(),
                        mtt_copy_engine::PauseState::Running
                    );
                }
                let texts = draw(&ctx, &runtime, &mut panel, size);
                let cancel = texts
                    .iter()
                    .find(|text| text.value == t!("copy_engine.cancel"))
                    .unwrap();
                click(&ctx, &runtime, &mut panel, size, cancel.rect.center());
                assert!(job.operation.progress.is_cancelled());
                assert!(!panel.minimized);
            }
        }
    }
}

#[test]
fn window_presents_local_and_unc_paths_without_changing_operation_paths() {
    for (source, destination, shown_source, shown_destination) in [
        (
            r"\\?\C:\Documents\file.txt",
            r"\\?\D:\Documents",
            r"C:\Documents\file.txt",
            r"D:\Documents",
        ),
        (
            r"\\?\UNC\server\share\file.txt",
            r"\\?\UNC\server\target",
            r"\\server\share\file.txt",
            r"\\server\target",
        ),
    ] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let job = runtime.start(vec![PathBuf::from(source)], PathBuf::from(destination));
        let mut panel = CopyPanelState::default();
        let size = egui::vec2(1200.0, 1000.0);
        for _ in 0..8 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let texts = draw(&ctx, &runtime, &mut panel, size);
        assert!(texts.iter().any(|text| text.value == shown_source));
        assert!(texts.iter().any(|text| text.value == shown_destination));
        assert!(!texts.iter().any(|text| text.value.starts_with(r"\\?\")));
        assert_eq!(job.operation.sources, vec![PathBuf::from(source)]);
        assert_eq!(job.operation.destination, PathBuf::from(destination));
    }
}

#[test]
fn verified_copies_say_so_while_they_run() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    use std::sync::atomic::Ordering;
    let shown = |texts: &[Text]| {
        texts.iter().any(|text| {
            text.value
                .contains(t!("copy_engine.verification_on").as_ref())
        })
    };
    let ctx = context_with_icon_font();
    let size = egui::vec2(1200.0, 1000.0);
    let runtime = CopyRuntime::default();
    let plain = runtime.start(vec![PathBuf::from("source/a.txt")], PathBuf::from("target"));
    let mut panel = CopyPanelState::default();
    for _ in 0..8 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    assert!(!shown(&draw(&ctx, &runtime, &mut panel, size)));
    plain.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });

    runtime.verify_copies.store(true, Ordering::Relaxed);
    let verified = runtime.start(vec![PathBuf::from("source/b.txt")], PathBuf::from("target"));
    for _ in 0..8 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    assert!(shown(&draw(&ctx, &runtime, &mut panel, size)));
    verified.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });
    assert!(!shown(&draw(&ctx, &runtime, &mut panel, size)));
}

#[test]
fn reading_copies_back_is_shown_as_its_own_progress() {
    use std::sync::atomic::Ordering;
    let ctx = context_with_icon_font();
    let size = egui::vec2(1200.0, 1000.0);
    let runtime = CopyRuntime::default();
    runtime.verify_copies.store(true, Ordering::Relaxed);
    let job = runtime.start(vec![PathBuf::from("source/a.bin")], PathBuf::from("target"));
    let progress = &job.operation.progress;
    progress.total_bytes.store(100 << 20, Ordering::Relaxed);
    progress.bytes_copied.store(100 << 20, Ordering::Relaxed);
    progress.bytes_verified.store(40 << 20, Ordering::Relaxed);
    progress.copying.store(true, Ordering::Relaxed);
    let mut panel = CopyPanelState::default();
    for _ in 0..8 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    let texts = draw(&ctx, &runtime, &mut panel, size);
    let has = |wanted: &str| texts.iter().any(|text| text.value == wanted);
    assert!(has(&t!("copy_engine.verifying")));
    assert!(has(&t!(
        "copy_engine.verified_amount",
        done = "40.0",
        total = "100.0"
    )));
    // Copied and 40% read back: 70% of the work.
    assert_eq!(progress.work(), (140 << 20, 200 << 20));
    assert!(texts.iter().any(|text| text.value == "70%"));
}
