use super::*;
use crate::domain::cleanup::{CleanupFileUsers, CleanupSkip};
use crate::domain::undo::FileIdentity;
use crate::infrastructure::copy_engine::{OperationText, Outcome, OutcomeKind};
use crate::infrastructure::windows::format_size;
use crate::ui::components::copy_progress_panel::indicator::CopyIndicator;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

fn deferred_lookup() -> Arc<CleanupFileUsers> {
    let id = FileIdentity {
        volume_serial: 1,
        file_index: 1,
    };
    Arc::new(CleanupFileUsers::new(id, 0))
}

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
        let skipped_items = if skipped {
            vec![CleanupSkip::new("file.tmp".into(), "access_denied")]
        } else {
            Vec::new()
        };
        progress.set_cleanup_report(1024, skipped_items.into());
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
        assert_eq!(visible(&result, "file.tmp"), skipped);
        assert_eq!(visible(&result, &t!("cleanup.skip.access_denied")), skipped);
        assert!(visible(&result, &t!("cleanup.space_freed")));
        assert!(visible(&result, &format_size(1024)));
        assert!(!visible(&result, &t!("operation_ui.pending", count = 1)));
        assert!(visible(&result, &t!("operation_ui.close")));
    }
}

#[test]
fn cleanup_result_updates_only_the_locked_item_when_windows_returns_programs() {
    let ctx = context_with_icon_font();
    ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let runtime = CopyRuntime::default();
    let job = runtime.start_cleanup(OperationText::CleanupDrive("C:".into()), false, 3);
    let progress = job.operation.deletion.as_ref().unwrap();
    progress.recycled();
    progress.failed();
    progress.failed();
    let mut folder = CleanupSkip::new(r"C:\Temp\folder".into(), "in_use");
    folder.locked_child = Some(r"\\?\C:\Temp\folder\nested\first.tmp".into());
    let users = deferred_lookup();
    users.scheduled.store(true, Relaxed);
    folder.file_users = Some(users.clone());
    progress.set_cleanup_report(
        4096,
        [
            folder,
            CleanupSkip::new("second.tmp".into(), "modified_since_scan"),
        ]
        .into(),
    );
    job.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: None,
    });
    let size = egui::vec2(900., 700.);
    let mut panel = CopyPanelState::default();
    let first = settle(&ctx, &runtime, &mut panel, size);
    assert!(visible(&first, &t!("cleanup.skip.in_use")));
    let label = "folder  ›  first.tmp";
    let name = first.iter().find(|text| text.value == label).unwrap();
    let _ = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![egui::Event::PointerMoved(name.rect.center())],
            ..Default::default()
        },
        |ui| {
            show(ui.ctx(), &runtime.jobs(), &mut panel);
        },
    );
    let hovered = settle(&ctx, &runtime, &mut panel, size);
    let paths = "C:\\Temp\\folder\nC:\\Temp\\folder\\nested\\first.tmp";
    assert!(hovered.iter().any(|text| text.value == paths));
    users.programs.set(Some("Editor, Viewer".into())).unwrap();
    let result = settle(&ctx, &runtime, &mut panel, size);
    for label in [
        t!("delete_engine.header_recycled", count = 1),
        t!("cleanup.recycled_size"),
        t!("cleanup.panel_skipped", count = 2),
        t!("cleanup.skip.in_use_by", programs = "Editor, Viewer"),
        t!("cleanup.skip.modified_since_scan"),
        t!("operation_ui.close"),
    ] {
        assert!(visible(&result, &label), "{label}");
    }
    assert!(visible(&result, &format_size(4096)));
    assert!(visible(&result, label));
    assert!(visible(&result, "second.tmp"));
    assert!(!visible(&result, &t!("cleanup.skip.in_use")));
}

#[test]
fn cancelled_cleanup_lists_pending_items_without_counting_them_as_failures() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let job = runtime.start_cleanup(OperationText::Key("cleanup.title"), true, 1);
    let progress = job.operation.deletion.as_ref().unwrap();
    progress.set_cleanup_report(0, [CleanupSkip::new("file.tmp".into(), "cancelled")].into());
    job.finish(Outcome {
        kind: OutcomeKind::Cancelled,
        message: None,
    });
    let mut panel = CopyPanelState::default();
    let result = settle(&ctx, &runtime, &mut panel, egui::vec2(900., 700.));
    assert!(visible(&result, "file.tmp"));
    assert!(visible(&result, &t!("cleanup.skip.cancelled")));
    assert!(visible(&result, &t!("operation_ui.pending", count = 1)));
    assert!(!visible(&result, &t!("cleanup.panel_skipped", count = 1)));
    assert_eq!(panel.search_error_count, 0);
}

#[test]
fn cleanup_scrolls_beyond_the_history_limit_and_keeps_close_visible() {
    let ctx = context_with_icon_font();
    theme::apply_scroll_style(&ctx);
    let runtime = CopyRuntime::default();
    let job = runtime.start_cleanup(OperationText::Key("cleanup.title"), true, 1000);
    let progress = job.operation.deletion.as_ref().unwrap();
    progress.failures.store(1000, Relaxed);
    let users = deferred_lookup();
    let mut items: Vec<_> = (0..1000)
        .map(|i| CleanupSkip::new(format!("file-{i}.tmp").into(), format!("shell_error_{i}")))
        .collect();
    items[998] = CleanupSkip::new("file-998.tmp".into(), "in_use");
    items[998].file_users = Some(users.clone());
    progress.set_cleanup_report(0, items.into());
    job.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: None,
    });
    let size = egui::vec2(920., 900.);
    let mut panel = CopyPanelState::default();
    let first = settle(&ctx, &runtime, &mut panel, size);
    let name = first
        .iter()
        .find(|text| text.value == "file-0.tmp")
        .unwrap();
    assert!(!first.iter().any(|text| text.value == "file-999.tmp"));
    assert!(!users.scheduled.load(Relaxed));
    let _ = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events: vec![
                egui::Event::PointerMoved(name.rect.center()),
                egui::Event::MouseWheel {
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., -1_000_000.),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |ui| {
            show(ui.ctx(), &runtime.jobs(), &mut panel);
        },
    );
    let last = settle(&ctx, &runtime, &mut panel, size);
    assert!(users.scheduled.load(Relaxed));
    assert!(visible(&last, &t!("cleanup.skip.in_use")));
    assert!(visible(&last, "file-999.tmp"));
    assert!(visible(
        &last,
        &t!("cleanup.skip.shell_error", code = "999")
    ));
    assert!(visible(&last, &t!("operation_ui.close")));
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
