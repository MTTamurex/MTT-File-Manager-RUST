use super::*;

#[test]
fn completed_recycle_permanent_and_mixed_operations_show_the_correct_counts_and_title() {
    for scale in [1.0, 2.0] {
        for mode in 0..3 {
            let ctx = context_with_icon_font();
            crate::ui::interface_scale::apply(&ctx, scale);
            let runtime = CopyRuntime::default();
            let job = runtime.start_delete(vec![PathBuf::from("source/file.txt")], mode == 1);
            let progress = job.operation.deletion.as_ref().unwrap();
            if mode != 1 {
                progress.recycled();
            }
            if mode != 0 {
                progress.removed();
            }
            if mode == 2 {
                progress
                    .used_permanent_fallback
                    .store(true, Ordering::Relaxed);
            }
            job.finish(Outcome {
                kind: OutcomeKind::Completed,
                message: None,
            });
            let mut panel = CopyPanelState::default();
            let mut labels = Vec::new();
            for _ in 0..8 {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1200.0, 1000.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        super::super::super::window::show(ui.ctx(), &runtime.jobs(), &mut panel);
                    },
                );
                labels.clear();
                for shape in output.shapes {
                    texts(&shape.shape, &mut labels);
                }
            }
            assert!(labels.contains(&t!("delete_engine.completed").into_owned()));
            let expected = match mode {
                0 => t!("delete_engine.header_recycled", count = 1),
                1 => t!("delete_engine.header_permanent", count = 1),
                _ => t!("delete_engine.header_mixed", recycled = 1, permanent = 1),
            };
            assert!(labels.iter().any(|label| label == &expected));
            assert_eq!(
                labels.iter().filter(|label| label.as_str() == "1").count(),
                0
            );
            assert_eq!(
                progress.removed.load(Ordering::Relaxed),
                if mode == 2 { 2 } else { 1 }
            );
        }
    }
}

#[test]
fn cancelled_before_confirmation_and_unconfirmed_shell_results_are_distinct() {
    for (kind, removed, child_removed, unconfirmed, pending) in [
        (OutcomeKind::Cancelled, false, false, 0, 3),
        (OutcomeKind::Cancelled, false, false, 1, 2),
        (OutcomeKind::Cancelled, false, true, 1, 2),
        (OutcomeKind::Cancelled, true, false, 0, 2),
        (OutcomeKind::Cancelled, true, false, 1, 1),
        (OutcomeKind::Cancelled, true, true, 2, 0),
        (OutcomeKind::Failed, true, true, 2, 0),
    ] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let job = runtime.start_delete_with_label(
            Vec::new(),
            true,
            Some(OperationText::Key("delete_engine.recycle_bin")),
        );
        let d = job.operation.deletion.as_ref().unwrap();
        d.total.store(3, Ordering::Relaxed);
        if removed {
            d.removed();
        }
        d.child_removed.store(child_removed, Ordering::Relaxed);
        d.unconfirmed.store(unconfirmed, Ordering::Relaxed);
        job.finish(Outcome {
            kind,
            message: None,
        });
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            card(ui, &job.operation, &[], Default::default(), false);
        });
        let mut labels = Vec::new();
        for shape in output.shapes {
            texts(&shape.shape, &mut labels);
        }
        assert_eq!(
            labels.contains(&t!("delete_engine.cancelled").into_owned()),
            kind == OutcomeKind::Cancelled && (removed || child_removed)
        );
        for count in 0..=3 {
            assert_eq!(
                labels.contains(&t!("operation_ui.pending", count = count).into_owned()),
                pending > 0 && count == pending
            );
            assert_eq!(
                labels.contains(&t!("operation_ui.unconfirmed", count = count).into_owned()),
                unconfirmed > 0 && count == unconfirmed
            );
        }
    }
}

#[test]
fn terminal_deletion_errors_are_shown_once() {
    let context = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![PathBuf::from("source/file.txt")], true);
    let progress = job.operation.deletion.as_ref().unwrap();
    progress.total.store(1, Ordering::Relaxed);
    progress.failed();
    let failure_message = t!("delete_engine.failed", count = 1).to_string();
    job.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: None,
    });

    let mut labels = Vec::new();
    let output = context.run_ui(egui::RawInput::default(), |ui| {
        super::super::card(ui, &job.operation, &[], Default::default(), false);
    });
    for shape in output.shapes {
        texts(&shape.shape, &mut labels);
    }

    assert_eq!(
        labels
            .iter()
            .filter(|label| label.as_str() == failure_message.as_str())
            .count(),
        1
    );
}

#[test]
fn terminal_deletion_error_keeps_failure_count_when_message_is_different() {
    let context = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![PathBuf::from("source/file.txt")], true);
    let progress = job.operation.deletion.as_ref().unwrap();
    progress.failed();
    let failure_count = t!("delete_engine.failed", count = 1).to_string();
    job.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: Some(OperationText::Plain("operation failed".into())),
    });

    let mut labels = Vec::new();
    let output = context.run_ui(egui::RawInput::default(), |ui| {
        super::super::card(ui, &job.operation, &[], Default::default(), false);
    });
    for shape in output.shapes {
        texts(&shape.shape, &mut labels);
    }

    let lines: Vec<_> = labels.iter().flat_map(|label| label.lines()).collect();
    assert_eq!(
        lines.iter().filter(|&&line| line == failure_count).count(),
        1
    );
    assert!(lines.contains(&"operation failed"));
}

#[test]
fn final_verified_counts_replace_partial_progress_without_an_error_status() {
    let context = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(Vec::new(), true);
    let progress = job.operation.deletion.as_ref().unwrap();
    progress.total.store(8, Ordering::Relaxed);
    for _ in 0..5 {
        progress.removed();
    }
    let _ = context.run_ui(egui::RawInput::default(), |ui| {
        super::super::card(ui, &job.operation, &[], Default::default(), false);
    });
    // A final verification supplies three removals missing from live callbacks.
    for _ in 0..3 {
        progress.removed();
    }
    job.finish(Outcome {
        kind: OutcomeKind::Completed,
        message: None,
    });
    let output = context.run_ui(egui::RawInput::default(), |ui| {
        super::super::card(ui, &job.operation, &[], Default::default(), false);
    });
    let mut labels = Vec::new();
    for shape in output.shapes {
        texts(&shape.shape, &mut labels);
    }
    assert!(labels
        .iter()
        .any(|label| label == &t!("delete_engine.header_permanent", count = 8)));
    assert!(!labels.iter().any(|label| label.contains('%')));
    assert!(!labels
        .iter()
        .any(|label| label == &t!("delete_engine.failed_title")));
}
