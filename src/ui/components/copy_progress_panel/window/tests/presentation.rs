use super::*;

#[test]
fn move_window_uses_move_status_and_retains_cancellation_details() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    for scale in [1.0, 2.0] {
        let ctx = egui::Context::default();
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
            message: Some(message.clone()),
        });
        let texts = draw(&ctx, &runtime, &mut panel, size);
        assert!(texts
            .iter()
            .any(|text| text.value == t!("move_engine.cancelled_title")));
        assert!(texts.iter().any(|text| text.value == message));
    }
}

fn click(
    ctx: &egui::Context,
    runtime: &CopyRuntime,
    panel: &mut CopyPanelState,
    size: egui::Vec2,
    pos: egui::Pos2,
) {
    for pressed in [true, false] {
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                show(ui.ctx(), &runtime.jobs(), panel);
            },
        );
    }
}

#[test]
fn operation_actions_are_right_aligned_visible_and_still_work() {
    for scale in [1.0, 2.0] {
        for size in [egui::vec2(1200.0, 1000.0), egui::vec2(600.0, 1000.0)] {
            for deletion in [false, true] {
                let ctx = egui::Context::default();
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
        let ctx = egui::Context::default();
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
    let ctx = egui::Context::default();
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
    let ctx = egui::Context::default();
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
