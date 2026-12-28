use super::keyboard::key;
use super::*;
use crate::infrastructure::delete_engine::confirmation::{ask, tests::wait_for_request, Kind};
use crate::ui::components::copy_progress_panel::card;
use egui::{Key, Modifiers};

#[test]
fn fallback_keeps_the_item_warning_and_scope_visible_alongside_another_job() {
    let small = egui::vec2(400., 260.);
    for (size, search, grouped, font_scale, resize) in [
        (small, false, true, 1.0, false),
        (small, true, true, 1.0, false),
        (small, false, true, 1.5, false),
        (small, false, true, 1.25, true),
        (egui::vec2(640., 360.), false, false, 1.0, false),
    ] {
        let ctx = context_with_icon_font();
        ctx.global_style_mut(|style| {
            for font in style.text_styles.values_mut() {
                font.size *= font_scale;
            }
        });
        let runtime = CopyRuntime::default();
        let mut panel = CopyPanelState::default();
        // Cover both card orders: only the last card benefits from scroll clamping.
        let copy = || runtime.start(vec!["source/copy.txt".into()], "target".into());
        let _before = (grouped && !search).then(copy);
        let job = runtime.start_delete(vec!["source/file.txt".into()], false);
        let _after = (grouped && search).then(copy);
        let op = job.operation.clone();
        let worker = std::thread::spawn(move || ask(&op, Kind::RecycleUnavailable, &op.sources));
        wait_for_request(&job.operation);
        let mut frame = |size, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events,
                    ..Default::default()
                },
                |ui| {
                    show_with(
                        ui.ctx(),
                        &runtime.jobs(),
                        &mut panel,
                        search,
                        |ui, job, m, reveal| card(ui, job, m, Default::default(), reveal),
                    );
                },
            )
        };
        if resize {
            for _ in 0..8 {
                frame(egui::vec2(1100., 900.), vec![]);
            }
        }
        for _ in 0..8 {
            frame(size, vec![]);
        }
        frame(
            size,
            vec![
                key(Key::Tab, true, Modifiers::SHIFT),
                key(Key::Tab, false, Modifiers::SHIFT),
            ],
        );
        for _ in 0..3 {
            frame(size, vec![]);
        }
        let mut texts = Vec::new();
        for shape in frame(size, vec![]).shapes {
            collect(&shape.shape, shape.clip_rect, &mut texts);
        }
        frame(size, vec![key(Key::Enter, true, Modifiers::NONE)]);
        let confirmation = &job.operation.deletion.as_ref().unwrap().confirmation;
        if confirmation.pending_info().is_some() {
            job.operation.progress.cancel();
        }
        let allowed = worker.join().unwrap();
        let visible = |label: &str| {
            texts.iter().any(|text| {
                text.value == label
                    && text
                        .clip
                        .intersect(ctx.viewport_rect())
                        .contains_rect(text.rect)
            })
        };
        assert!(visible(&t!("operation_ui.irreversible")) || visible(&t!("operation_ui.bypass")));
        for label in [
            "file.txt".into(),
            t!("delete_engine.fallback_confirm"),
            t!("delete_engine.apply_to_remaining"),
            t!("delete_engine.confirm_permanent"),
            t!("copy_engine.cancel"),
        ] {
            assert!(
                visible(&label),
                "{size:?}: {label} clipped: scale {font_scale}, grouped={grouped}, {:?}",
                texts
                    .iter()
                    .map(|t| (&t.value, t.rect, t.clip))
                    .collect::<Vec<_>>()
            );
        }
        assert!(allowed, "{size:?}");
    }
}

#[test]
fn shrinking_an_open_decision_keeps_keyboard_cancellation_in_view() {
    for search in [false, true] {
        for activation in [Key::Enter, Key::Escape] {
            let ctx = context_with_icon_font();
            let runtime = CopyRuntime::default();
            let mut panel = CopyPanelState::default();
            let _copy = runtime.start(vec!["source/copy.txt".into()], "target".into());
            let paths = (0..20)
                .map(|i| format!("source/file-{i}.txt").into())
                .collect();
            let job = runtime.start_delete(paths, true);
            let op = job.operation.clone();
            let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
            wait_for_request(&job.operation);
            let mut visible = false;
            for step in 0..18 {
                let size = if step < 8 {
                    egui::vec2(1100., 900.)
                } else {
                    egui::vec2(800., 520.)
                };
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    ..Default::default()
                };
                if step == 17 {
                    input.events.push(key(activation, true, Modifiers::NONE));
                }
                let _ = ctx.run_ui(input, |ui| {
                    show_with(
                        ui.ctx(),
                        &runtime.jobs(),
                        &mut panel,
                        search,
                        |ui, job, metrics, reveal| {
                            card(ui, job, metrics, Default::default(), reveal)
                        },
                    );
                });
                if step == 16 {
                    visible = ctx
                        .memory(|m| m.focused())
                        .and_then(|id| ctx.read_response(id))
                        .is_some_and(|r| {
                            ctx.viewport_rect().contains_rect(r.rect)
                                && r.interact_rect.contains(r.rect.center())
                        });
                }
            }
            let cancelled = job.operation.progress.is_cancelled();
            job.operation.progress.cancel();
            assert!(!worker.join().unwrap());
            assert!(
                visible && cancelled,
                "{search} {activation:?}: visible={visible}, cancelled={cancelled}"
            );
        }
    }
}
