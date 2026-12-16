use super::*;
use crate::infrastructure::copy_engine::{OperationText, Outcome, OutcomeKind};
use crate::infrastructure::delete_engine::confirmation::{ask, Kind};
use std::time::{Duration, Instant};

#[test]
fn search_and_minimized_indicators_keep_failures_prior_to_cancellation() {
    use crate::ui::components::copy_progress_panel::indicator::CopyIndicator;
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let cancelled = runtime.start(vec!["source/file.txt".into()], "target".into());
    cancelled.finish(Outcome {
        kind: OutcomeKind::Cancelled,
        message: None,
    });
    let failed = runtime.start_move(vec!["source/other.txt".into()], "target".into());
    failed.finish(Outcome {
        kind: OutcomeKind::Cancelled,
        message: Some(OperationText::TransferFailures(
            [mtt_copy_engine::ItemFailure {
                path: "source/other.txt".into(),
                reason: "I/O".into(),
            }]
            .into(),
        )),
    });
    let active = runtime.start_delete(vec!["source/item.txt".into()], false);
    let summary = CopyIndicator::from_runtime(&runtime).unwrap();
    assert_eq!(
        (summary.finished, summary.failed, summary.active),
        (2, 1, 1)
    );
    let mut panel = CopyPanelState {
        search_errors_open: true,
        ..Default::default()
    };
    let mut visible = Vec::new();
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        visible.clear();
        let window = show_with(
            ui.ctx(),
            &runtime.jobs(),
            &mut panel,
            true,
            |_, job, _, _| {
                visible.push(job.sources[0].clone());
                false
            },
        );
        assert!(window.over_search);
    });
    assert_eq!(panel.search_error_count, 1);
    assert_eq!(visible, failed.operation.sources);
    assert!(!active.operation.progress.is_cancelled());
}

#[test]
fn interrupted_transfers_before_the_first_file_report_created_directories() {
    for (moving, kind) in [
        (false, OutcomeKind::Cancelled),
        (true, OutcomeKind::Cancelled),
        (false, OutcomeKind::Failed),
        (true, OutcomeKind::Failed),
    ] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let sources = vec!["source/folder".into()];
        let (job, message) = if moving {
            (
                runtime.start_move(sources, "target".into()),
                t!("move_engine.cancelled"),
            )
        } else {
            (
                runtime.start(sources, "target".into()),
                t!("copy_engine.cancelled"),
            )
        };
        job.operation
            .progress
            .directories_created
            .store(2, std::sync::atomic::Ordering::Relaxed);
        let message = if kind == OutcomeKind::Failed {
            "Operation failed".into()
        } else {
            message
        };
        job.finish(Outcome {
            kind,
            message: (kind == OutcomeKind::Failed)
                .then(|| OperationText::Plain(message.to_string())),
        });
        let mut panel = CopyPanelState::default();
        let size = egui::vec2(1200., 900.);
        for _ in 0..5 {
            draw(&ctx, &runtime, &mut panel, size);
        }
        let texts = draw(&ctx, &runtime, &mut panel, size);
        assert!(texts.iter().any(|text| text.value == message));
        assert!(texts
            .iter()
            .any(|text| text.value == t!("operation_ui.created_folders", count = 2)));
        assert!(!texts.iter().any(|text| text
            .value
            .contains(t!("move_engine.folders_moved", count = 2).as_ref())));
    }
}

#[test]
fn close_cancels_pending_copy_move_and_delete_confirmations_without_authorization() {
    for scale in [1.0, 2.0] {
        for kind in 0..3 {
            let root = tempfile::tempdir().unwrap();
            let source = root.path().join("source");
            let target = root.path().join("target");
            std::fs::create_dir(&source).unwrap();
            std::fs::create_dir(&target).unwrap();
            let file = source.join("file.txt");
            std::fs::write(&file, b"source").unwrap();
            std::fs::write(target.join("file.txt"), b"old target").unwrap();
            let runtime = CopyRuntime::default();
            let job = match kind {
                0 => runtime.start(vec![file.clone()], target.clone()),
                1 => runtime.start_move(vec![file.clone()], target.clone()),
                _ => runtime.start_delete(vec![file.clone()], true),
            };
            let operation = job.operation.clone();
            let (sender, receiver) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                let refused = if kind == 2 {
                    !ask(&operation, Kind::Permanent, &operation.sources)
                } else {
                    let result = if kind == 0 {
                        mtt_copy_engine::copy_with_conflicts(
                            &operation.sources,
                            &operation.destination,
                            &operation.progress,
                        )
                    } else {
                        mtt_copy_engine::move_with_conflicts(
                            &operation.sources,
                            &operation.destination,
                            &operation.progress,
                        )
                    };
                    matches!(result, Err(error) if error.kind() == std::io::ErrorKind::Interrupted)
                };
                let _ = sender.send(refused);
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let pending = if let Some(deletion) = &job.operation.deletion {
                    deletion.confirmation.pending().is_some()
                } else {
                    job.operation.progress.conflicts.pending().is_some()
                };
                if pending {
                    break;
                }
                assert!(Instant::now() < deadline, "Confirmation was not published");
                std::thread::yield_now();
            }
            if kind != 2 {
                job.operation.progress.pause();
            }
            let ctx = context_with_icon_font();
            crate::ui::interface_scale::apply(&ctx, scale);
            let size = egui::vec2(1200.0, 1000.0);
            let mut panel = CopyPanelState::default();
            for _ in 0..8 {
                draw(&ctx, &runtime, &mut panel, size);
            }
            let position = ctx
                .read_response(controls::close_id(true, &runtime.jobs()))
                .unwrap()
                .rect
                .center();
            for pressed in [true, false] {
                let _ = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        events: vec![
                            egui::Event::PointerMoved(position),
                            egui::Event::PointerButton {
                                pos: position,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |ui| assert!(show(ui.ctx(), &runtime.jobs(), &mut panel).is_empty()),
                );
            }
            assert!(!panel.minimized);
            assert!(runtime.jobs().is_empty());
            assert!(
                super::super::super::indicator::CopyIndicator::from_runtime(&runtime).is_none()
            );
            assert!(job.operation.progress.is_cancelled());
            let answer = receiver.recv_timeout(Duration::from_secs(3));
            if answer.is_err() {
                job.operation.progress.cancel();
            }
            worker.join().unwrap();
            assert_eq!(answer, Ok(true));
            assert!(job.operation.progress.conflicts.pending().is_none());
            assert!(job
                .operation
                .deletion
                .as_ref()
                .is_none_or(|deletion| deletion.confirmation.pending().is_none()));
            job.finish(Outcome {
                kind: OutcomeKind::Cancelled,
                message: None,
            });
            assert!(!panel.minimized);
            assert!(runtime.jobs().is_empty());
            assert_eq!(std::fs::read(&file).unwrap(), b"source");
            assert_eq!(
                std::fs::read(target.join("file.txt")).unwrap(),
                b"old target"
            );
            root.close().unwrap();
        }
    }
}
