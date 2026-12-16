use super::*;
use crate::infrastructure::copy_engine::{OperationText, Outcome, OutcomeKind};
use crate::ui::components::copy_progress_panel::indicator::CopyIndicator;
use std::sync::atomic::Ordering::Relaxed;

#[test]
fn cleanup_uses_the_deletion_panel_alone_and_beside_other_operations() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let size = egui::vec2(1100., 1000.);
    let mut panel = CopyPanelState::default();
    let cleanup = runtime.start_cleanup(OperationText::CleanupDrive("C:".into()), false, 2);
    let progress = cleanup.operation.deletion.as_ref().unwrap();
    progress.recycled();
    progress.set_current(Some(std::path::Path::new("file.tmp")));
    let alone = settle(&ctx, &runtime, &mut panel, size);
    runtime.enabled.store(true, Relaxed);
    let bin = runtime.start_delete_with_label(
        Vec::new(),
        true,
        Some(OperationText::Key("delete_engine.recycle_bin")),
    );
    let mixed = settle(&ctx, &runtime, &mut panel, size);
    for texts in [&alone, &mixed] {
        assert!(visible(texts, &t!("delete_engine.recycling")));
        assert!(visible(texts, "50%"));
        assert!(visible(
            texts,
            &t!("operation_ui.items", done = 1, total = 2)
        ));
        assert!(visible(texts, &t!("cleanup.title_drive", drive = "C:")));
        assert!(visible(texts, &t!("operation_ui.current")));
        assert!(visible(texts, "file.tmp"));
        assert!(visible(texts, &t!("copy_engine.cancel")));
    }
    assert!(visible(&mixed, &t!("operation_ui.panel", count = 2)));
    assert!(visible(&mixed, &t!("delete_engine.deleting")));
    let cancel = mixed
        .iter()
        .find(|text| text.value == t!("copy_engine.cancel"))
        .unwrap();
    click(&ctx, &runtime, &mut panel, size, cancel.rect.center());
    assert!(cleanup.operation.progress.is_cancelled());
    assert!(!bin.operation.progress.is_cancelled());
    cleanup.finish(Outcome {
        kind: OutcomeKind::Cancelled,
        message: None,
    });
    let finished = settle(&ctx, &runtime, &mut panel, size);
    assert!(visible(&finished, &t!("delete_engine.cancelled")));
    assert!(visible(
        &finished,
        &t!("delete_engine.header_recycled", count = 1)
    ));
    assert!(visible(&finished, &t!("operation_ui.pending", count = 1)));
    assert!(visible(&finished, &t!("operation_ui.close")));
    assert!(visible(&finished, &t!("copy_engine.cancel")));
}

#[test]
fn permanent_cleanup_result_distinguishes_removals_from_skipped_items() {
    for skipped in [false, true] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let job = runtime.start_cleanup(OperationText::Key("cleanup.title"), true, 2);
        let progress = job.operation.deletion.as_ref().unwrap();
        progress.removed();
        let mut panel = CopyPanelState::default();
        let size = egui::vec2(900., 700.);
        let active = settle(&ctx, &runtime, &mut panel, size);
        assert!(visible(&active, &t!("delete_engine.deleting")));
        assert!(visible(&active, "50%"));
        let kind = if skipped {
            progress.failed();
            OutcomeKind::Failed
        } else {
            progress.removed();
            OutcomeKind::Completed
        };
        job.finish(Outcome {
            kind,
            message: None,
        });
        let result = settle(&ctx, &runtime, &mut panel, size);
        let count = if skipped { 1 } else { 2 };
        assert!(visible(
            &result,
            &t!("delete_engine.header_permanent", count = count)
        ));
        assert_eq!(
            visible(&result, &t!("cleanup.panel_skipped", count = 1)),
            skipped
        );
        assert!(!visible(&result, &t!("operation_ui.pending", count = 1)));
        assert!(visible(&result, &t!("operation_ui.close")));
    }
}

#[test]
fn cleanup_cancel_stays_in_place_when_the_first_path_and_skip_arrive() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let job = runtime.start_cleanup(OperationText::Key("cleanup.title"), false, 4);
    let progress = job.operation.deletion.as_ref().unwrap();
    let mut panel = CopyPanelState::default();
    let size = egui::vec2(960., 800.);
    let cancel = |texts: &[Text]| {
        texts
            .iter()
            .find(|text| text.value == t!("copy_engine.cancel"))
            .unwrap()
            .rect
            .center()
    };
    let before = cancel(&settle(&ctx, &runtime, &mut panel, size));
    progress.set_current(Some(std::path::Path::new("file.tmp")));
    let current = settle(&ctx, &runtime, &mut panel, size);
    assert!(visible(&current, "file.tmp"));
    assert!(before.distance(cancel(&current)) <= 1.);
    progress.failed();
    let skipped = settle(&ctx, &runtime, &mut panel, size);
    assert!(visible(&skipped, &t!("operation_ui.skipped", count = 1)));
    assert!(before.distance(cancel(&skipped)) <= 1.);
    click(&ctx, &runtime, &mut panel, size, before);
    assert!(job.operation.progress.is_cancelled());
}

#[test]
fn cancel_is_reachable_at_minimum_window_size_with_large_text() {
    let ctx = context_with_icon_font();
    crate::ui::interface_scale::apply(&ctx, 2.);
    ctx.global_style_mut(|style| {
        for font in style.text_styles.values_mut() {
            font.size *= 1.5;
        }
    });
    let runtime = CopyRuntime::default();
    let job = runtime.start_cleanup(OperationText::CleanupDrive("C:".into()), true, 2000);
    let progress = job.operation.deletion.as_ref().unwrap();
    progress.set_current(Some(std::path::Path::new("file.tmp")));
    progress.failed();
    let mut panel = CopyPanelState::default();
    let size = egui::vec2(400., 260.);
    let texts = settle(&ctx, &runtime, &mut panel, size);
    let cancel = texts
        .iter()
        .find(|text| text.value == t!("copy_engine.cancel"))
        .expect("Cancel must be visible without scrolling");
    assert!(cancel
        .clip
        .intersect(ctx.viewport_rect())
        .contains_rect(cancel.rect));
    click(&ctx, &runtime, &mut panel, size, cancel.rect.center());
    assert!(job.operation.progress.is_cancelled());
}

#[test]
fn cancelling_after_a_skip_keeps_the_warning_and_pending_count() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let job = runtime.start_cleanup(OperationText::Key("cleanup.title"), true, 1000);
    let progress = job.operation.deletion.as_ref().unwrap();
    progress.permanently_removed.store(998, Relaxed);
    progress.failed();
    let mut panel = CopyPanelState::default();
    let size = egui::vec2(960., 800.);
    let active = settle(&ctx, &runtime, &mut panel, size);
    assert!(visible(&active, "99%"));
    job.finish(Outcome {
        kind: OutcomeKind::Cancelled,
        message: None,
    });
    let result = settle(&ctx, &runtime, &mut panel, size);
    assert!(visible(&result, &t!("operation_ui.pending", count = 1)));
    let warnings = result
        .iter()
        .flat_map(|text| text.value.lines())
        .collect::<Vec<_>>();
    for line in [
        t!("delete_engine.cancelled"),
        t!("cleanup.panel_skipped", count = 1),
    ] {
        assert_eq!(warnings.iter().filter(|&&text| text == line).count(), 1);
    }
    assert_eq!(panel.search_error_count, 1);
    assert_eq!(CopyIndicator::from_runtime(&runtime).unwrap().failed, 1);
}
