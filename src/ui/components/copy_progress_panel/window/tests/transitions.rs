use super::*;
use crate::infrastructure::copy_engine::{OperationText, Outcome, OutcomeKind};
use crate::infrastructure::delete_engine::confirmation::{ask, tests::wait_for_request, Kind};
use crate::ui::components::copy_progress_panel::{indicator::CopyIndicator, summary::Summary};
use std::sync::atomic::Ordering::Relaxed;

fn visible(texts: &[Text], label: &str) -> bool {
    texts
        .iter()
        .any(|text| text.value == label && text.clip.contains_rect(text.rect))
}

fn press_key(
    ctx: &egui::Context,
    runtime: &CopyRuntime,
    panel: &mut CopyPanelState,
    size: egui::Vec2,
    key: egui::Key,
) {
    let _ = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .into(),
            ..Default::default()
        },
        |ui| {
            show(ui.ctx(), &runtime.jobs(), panel);
        },
    );
}

#[test]
fn a_new_decision_restores_and_reveals_the_bottom_card_once() {
    let ctx = context_with_icon_font();
    let size = egui::vec2(820., 580.);
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let _copies: Vec<_> = (0..4)
        .map(|_| runtime.start(vec!["source/file.txt".into()], "target".into()))
        .collect();
    let deletion = runtime.start_delete(vec!["source/other.txt".into()], true);
    for _ in 0..8 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    let before = draw(&ctx, &runtime, &mut panel, size);
    assert!(!visible(&before, &t!("delete_engine.deleting")));
    panel.minimize();
    let operation = deletion.operation.clone();
    let worker = std::thread::spawn(move || ask(&operation, Kind::Permanent, &operation.sources));
    wait_for_request(&deletion.operation);
    for _ in 0..8 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    let after = draw(&ctx, &runtime, &mut panel, size);
    let restored = !panel.minimized;
    panel.minimize();
    draw(&ctx, &runtime, &mut panel, size);
    deletion.operation.progress.cancel();
    assert!(!worker.join().unwrap());
    assert!(restored);
    assert!(visible(
        &after,
        &format!("{} (1)", t!("copy_engine.conflict_title"))
    ));
    assert!(visible(&after, &t!("operation_ui.bypass")));
    assert!(visible(&after, &t!("delete_engine.confirm_permanent")));
    assert!(
        panel.minimized,
        "An existing decision must not force another restore"
    );
}

#[test]
fn simultaneous_decisions_reveal_the_next_card_with_cancel_focused() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let size = egui::vec2(820., 580.);
    let first = runtime.start_delete(vec!["source/first.txt".into()], false);
    let _copies: Vec<_> = (0..4)
        .map(|_| runtime.start(vec!["source/file.txt".into()], "target".into()))
        .collect();
    let last = runtime.start_delete(vec!["source/last.txt".into()], true);
    let start = |job: &crate::infrastructure::copy_engine::CopyJob, kind| {
        let operation = job.operation.clone();
        let worker = std::thread::spawn(move || ask(&operation, kind, &operation.sources));
        wait_for_request(&job.operation);
        worker
    };
    let first_worker = start(&first, Kind::Recycle);
    let last_worker = start(&last, Kind::Permanent);
    let mut cancel_visible = || {
        for _ in 0..8 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let texts = draw(&ctx, &runtime, &mut panel, size);
        press_key(&ctx, &runtime, &mut panel, size, egui::Key::Enter);
        texts
    };
    let both = cancel_visible();
    let only_last_cancelled =
        last.operation.progress.is_cancelled() && !first.operation.progress.is_cancelled();
    let remaining = cancel_visible();
    let first_cancelled = first.operation.progress.is_cancelled();
    first.operation.progress.cancel();
    last.operation.progress.cancel();
    assert!(!first_worker.join().unwrap());
    assert!(!last_worker.join().unwrap());
    assert!(visible(
        &both,
        &format!("{} (2)", t!("copy_engine.conflict_title"))
    ));
    assert!(visible(&both, &t!("delete_engine.confirm_permanent")));
    assert!(only_last_cancelled);
    assert!(visible(&remaining, &t!("operation_ui.recycle_one")));
    assert!(first_cancelled);
}

#[test]
fn escape_immediately_after_focus_changes_cancels_only_the_new_decision() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let size = egui::vec2(1200., 1000.);
    let first = runtime.start_delete(vec!["source/first.txt".into()], false);
    let second = runtime.start_delete(vec!["source/second.txt".into()], true);
    let mut workers = Vec::new();
    for (job, kind, frames) in [(&first, Kind::Recycle, 6), (&second, Kind::Permanent, 1)] {
        let operation = job.operation.clone();
        workers.push(std::thread::spawn(move || {
            ask(&operation, kind, &operation.sources)
        }));
        wait_for_request(&job.operation);
        for _ in 0..frames {
            draw(&ctx, &runtime, &mut panel, size);
        }
    }
    press_key(&ctx, &runtime, &mut panel, size, egui::Key::Escape);
    let cancelled = [
        first.operation.progress.is_cancelled(),
        second.operation.progress.is_cancelled(),
    ];
    first.operation.progress.cancel();
    second.operation.progress.cancel();
    for worker in workers {
        assert!(!worker.join().unwrap());
    }
    assert_eq!(cancelled, [false, true]);
}

#[test]
fn restoring_refocuses_cancel_on_the_same_pending_decision() {
    for key in [egui::Key::Enter, egui::Key::Escape] {
        let ctx = context_with_icon_font();
        let size = egui::vec2(820., 580.);
        let runtime = CopyRuntime::default();
        let mut panel = CopyPanelState::default();
        let first = runtime.start_delete(vec!["source/first.txt".into()], true);
        let last = runtime.start_delete(vec!["source/last.txt".into()], false);
        // The newest request may belong to the oldest operation.
        let mut workers = Vec::new();
        for (job, kind) in [(&last, Kind::Recycle), (&first, Kind::Permanent)] {
            let operation = job.operation.clone();
            workers.push(std::thread::spawn(move || {
                ask(&operation, kind, &operation.sources)
            }));
            wait_for_request(&job.operation);
            for _ in 0..6 {
                draw(&ctx, &runtime, &mut panel, size);
            }
        }
        let minimize = ctx
            .read_response(egui::Id::new(controls::MINIMIZE_ID))
            .unwrap();
        click(&ctx, &runtime, &mut panel, size, minimize.rect.center());
        for _ in 0..4 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let stayed_minimized = panel.minimized;
        panel.restore();
        for _ in 0..6 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        press_key(&ctx, &runtime, &mut panel, size, key);
        let cancelled = first.operation.progress.is_cancelled();
        let other_cancelled = last.operation.progress.is_cancelled();
        first.operation.progress.cancel();
        last.operation.progress.cancel();
        for worker in workers {
            assert!(!worker.join().unwrap());
        }
        assert!(stayed_minimized);
        assert!(
            cancelled && !other_cancelled,
            "Wrong focus after restore: {key:?}"
        );
    }
}

#[test]
fn first_physical_move_byte_does_not_reweight_the_other_jobs() {
    let runtime = CopyRuntime::default();
    let copy = runtime.start(vec!["source/a.bin".into()], "target".into());
    runtime.verify_copies.store(true, Relaxed);
    let moved = runtime.start_move(vec!["source/b.bin".into()], "target".into());
    for job in [&copy, &moved] {
        job.operation.progress.copying.store(true, Relaxed);
        job.operation.progress.total_bytes.store(100 << 20, Relaxed);
    }
    copy.operation
        .progress
        .bytes_copied
        .store(90 << 20, Relaxed);
    let p = &moved.operation.progress;
    let panel = CopyPanelState::default();
    for (bytes, physical, worked) in [(0, 0, 90), (1, 1, 91), (11, 1, 111), (12, 2, 112)] {
        p.bytes_copied.store(bytes << 20, Relaxed);
        p.telemetry.transferred.store(physical << 20, Relaxed);
        p.telemetry.renamed.store((bytes - physical) << 20, Relaxed);
        let expected = worked as f32 / 300.;
        assert_eq!(
            CopyIndicator::from_runtime(&runtime).unwrap().fraction,
            Some(expected)
        );
        assert_eq!(
            Summary::from_jobs(&runtime.jobs(), &panel).unwrap().label(),
            format!("{:.0}%", expected * 100.)
        );
    }
}

#[test]
fn reads_between_callback_counters_never_credit_an_extra_pass() {
    use crate::ui::components::copy_progress_panel::TransferWork;
    let runtime = CopyRuntime::default();
    runtime.verify_copies.store(true, Relaxed);
    let job = runtime.start_move(vec!["source/file.bin".into()], "target".into());
    let p = &job.operation.progress;
    p.copying.store(true, Relaxed);
    p.total_bytes.store(100, Relaxed);
    p.telemetry.renamed.store(10, Relaxed);
    p.bytes_copied.store(10, Relaxed);
    let read = || TransferWork::read(&job.operation).progress().0;
    assert_eq!(read(), 20);
    for transferred in [10, 40, 90] {
        // Pause the callback between its two stores instead of racing the scheduler.
        p.bytes_copied.store(10 + transferred, Relaxed);
        let during = read();
        p.telemetry.transferred.store(transferred, Relaxed);
        let after = read();
        assert!(during <= after);
        assert_eq!(after, 20 + transferred);
    }
}

#[test]
fn verification_only_counts_physical_readback_for_moves_in_all_views() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    runtime.verify_copies.store(true, Relaxed);
    let job = runtime.start_move(vec!["source/file.bin".into()], "target".into());
    let p = &job.operation.progress;
    p.copying.store(true, Relaxed);
    p.total_bytes.store(100, Relaxed);
    let mut panel = CopyPanelState::default();
    let size = egui::vec2(960., 840.);
    for (copied, physical, read_back, percent, verifying) in [
        (50, 0, 0, 50, false),
        (100, 0, 0, 100, false),
        (100, 100, 40, 70, true),
        (100, 40, 10, 85, true),
        (100, 40, 40, 100, false),
    ] {
        p.bytes_copied.store(copied, Relaxed);
        p.telemetry.transferred.store(physical, Relaxed);
        p.telemetry.renamed.store(copied - physical, Relaxed);
        p.bytes_verified.store(read_back, Relaxed);
        for _ in 0..5 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let texts = draw(&ctx, &runtime, &mut panel, size);
        assert_eq!(visible(&texts, &t!("copy_engine.verifying")), verifying);
        assert_eq!(visible(&texts, &t!("move_engine.moving")), !verifying);
        let label = format!("{percent}%");
        assert!(visible(&texts, &label));
        assert_eq!(
            Summary::from_jobs(&runtime.jobs(), &panel).unwrap().label(),
            label
        );
        assert_eq!(
            CopyIndicator::from_runtime(&runtime).unwrap().fraction,
            Some(percent as f32 / 100.)
        );
    }
}

#[test]
fn cleanup_keeps_its_original_controls_alone_and_beside_mtt_operations() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let size = egui::vec2(1100., 1000.);
    let mut panel = CopyPanelState::default();
    let cleanup = runtime.start_cleanup("Cleanup".into(), false);
    let progress = cleanup.operation.deletion.as_ref().unwrap();
    progress.total.store(2, Relaxed);
    progress.recycled();
    let mut render = || {
        for _ in 0..6 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        draw(&ctx, &runtime, &mut panel, size)
    };
    let alone = render();
    assert!(visible(
        &alone,
        &t!("delete_engine.header_recycled", count = 1)
    ));
    assert!(visible(&alone, &t!("delete_engine.mode")));
    assert!(visible(&alone, &t!("copy_engine.cancel")));
    runtime.enabled.store(true, Relaxed);
    let bin = runtime.start_delete_with_label(
        Vec::new(),
        true,
        Some(OperationText::Key("delete_engine.recycle_bin")),
    );
    let mixed = render();
    assert!(visible(&mixed, &t!("delete_engine.deleting")));
    assert_eq!(
        mixed
            .iter()
            .filter(|text| text.value == t!("delete_engine.mode"))
            .count(),
        1
    );
    assert!(visible(
        &mixed,
        &t!("delete_engine.progress_count", completed = 1, total = 2)
    ));
    bin.operation.close();
    cleanup.finish(Outcome {
        kind: OutcomeKind::Cancelled,
        message: None,
    });
    let finished = render();
    assert!(visible(&finished, "×"));
    assert!(!visible(&finished, &t!("operation_ui.close")));
}
