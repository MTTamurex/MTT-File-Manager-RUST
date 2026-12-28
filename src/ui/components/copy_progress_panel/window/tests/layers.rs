use super::*;
use crate::infrastructure::copy_engine::OperationText;
use crate::infrastructure::delete_engine::confirmation::{ask, tests::wait_for_request, Kind};
use crate::ui::components::copy_progress_panel::card;
use egui::{Key, Modifiers, Order};

fn escape() -> egui::Event {
    egui::Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn search_indicator_opens_only_failures_and_close_preserves_other_jobs() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    use crate::ui::components::copy_progress_panel::indicator;
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let active = runtime.start(vec!["source/file.txt".into()], "target".into());
    let failed = runtime.start_delete(vec!["source/other.txt".into()], false);
    let mut panel = CopyPanelState::default();
    let frame = |panel: &mut CopyPanelState, events| {
        let mut button = None;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 900.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                let window = show_with(
                    ui.ctx(),
                    &runtime.jobs(),
                    panel,
                    true,
                    |ui, op, metrics, reveal| card(ui, op, metrics, Default::default(), reveal),
                );
                for id in window.dismissed {
                    runtime.dismiss(id);
                }
                if !panel.search_errors_open {
                    button =
                        indicator::search_errors(ui, panel).map(|response| response.rect.center());
                }
            },
        );
        let mut texts = Vec::new();
        for shape in output.shapes {
            collect(&shape.shape, shape.clip_rect, &mut texts);
        }
        (button, texts)
    };
    let click = |panel: &mut CopyPanelState, pos| {
        for pressed in [true, false] {
            frame(
                panel,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    };
    assert!(frame(&mut panel, vec![]).0.is_none());
    panel.minimize();
    failed.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: Some(OperationText::Plain("Operation failed".into())),
    });
    let (button, texts) = frame(&mut panel, vec![]);
    assert_eq!(panel.search_error_count, 1);
    assert!(!texts.iter().any(|text| text.value == "Operation failed"));
    click(&mut panel, button.unwrap());
    assert!(panel.search_errors_open && !panel.minimized);
    for _ in 0..5 {
        frame(&mut panel, vec![]);
    }
    let (button, texts) = frame(&mut panel, vec![]);
    assert!(button.is_none());
    assert!(texts.iter().any(|text| text.value == "Operation failed"));
    assert!(!texts
        .iter()
        .any(|text| text.value == t!("copy_engine.cancel")));
    frame(&mut panel, vec![escape()]);
    assert!(!panel.search_errors_open);
    let button = frame(&mut panel, vec![]).0.unwrap();
    click(&mut panel, button);
    for _ in 0..5 {
        frame(&mut panel, vec![]);
    }
    let close = ctx
        .read_response(controls::close_id(false, &runtime.jobs()[1..]))
        .unwrap();
    click(&mut panel, close.rect.center());
    assert!(frame(&mut panel, vec![]).0.is_none());
    assert!(!panel.search_errors_open);
    assert_eq!(runtime.jobs().len(), 1);
    assert!(!active.operation.progress.is_cancelled());
}

#[test]
fn releasing_search_error_close_after_a_decision_appears_does_not_cancel_jobs() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let active = runtime.start(vec!["source/file.txt".into()], "target".into());
    let deletion = runtime.start_delete(vec!["source/item.txt".into()], true);
    let failed = runtime.start_delete(vec!["source/other.txt".into()], false);
    failed.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: Some(OperationText::Plain("Operation failed".into())),
    });
    let mut panel = CopyPanelState {
        search_errors_open: true,
        ..Default::default()
    };
    let mut frame = |events| {
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 900.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                for id in show_with(
                    ui.ctx(),
                    &runtime.jobs(),
                    &mut panel,
                    true,
                    |ui, op, metrics, reveal| card(ui, op, metrics, Default::default(), reveal),
                )
                .dismissed
                {
                    runtime.dismiss(id);
                }
            },
        );
    };
    for _ in 0..6 {
        frame(vec![]);
    }
    let close = controls::close_id(false, &runtime.jobs()[2..]);
    let pos = ctx.read_response(close).unwrap().rect.center();
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(vec![egui::Event::PointerMoved(pos), pointer(true)]);
    assert!(ctx
        .read_response(close)
        .unwrap()
        .is_pointer_button_down_on());
    let op = deletion.operation.clone();
    let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
    wait_for_request(&deletion.operation);
    frame(vec![pointer(false)]);
    let waiting = deletion
        .operation
        .deletion
        .as_ref()
        .unwrap()
        .confirmation
        .pending_info();
    let cancelled = deletion.operation.progress.is_cancelled();
    deletion.operation.progress.cancel();
    assert!(!worker.join().unwrap());
    assert!(waiting.is_some() && !cancelled);
    assert!(!active.operation.progress.is_cancelled());
    assert_eq!(runtime.jobs().len(), 3);
}

#[test]
fn enter_minimizing_errors_returns_keyboard_to_search_on_the_next_frame() {
    use crate::infrastructure::copy_engine::{Outcome, OutcomeKind};
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let failed = runtime.start_delete(vec!["source/file.txt".into()], true);
    failed.finish(Outcome {
        kind: OutcomeKind::Failed,
        message: None,
    });
    let mut panel = CopyPanelState {
        search_errors_open: true,
        ..Default::default()
    };
    let frame = |panel: &mut CopyPanelState, events| {
        let mut covered = false;
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let window = show_with(
                    ui.ctx(),
                    &runtime.jobs(),
                    panel,
                    true,
                    |ui, op, m, reveal| card(ui, op, m, Default::default(), reveal),
                );
                covered = window.over_search;
                if !covered {
                    assert!(!ui.input(|i| i.key_pressed(Key::Enter)));
                }
            },
        );
        covered
    };
    for _ in 0..6 {
        assert!(frame(&mut panel, vec![]));
    }
    ctx.memory_mut(|m| m.request_focus(egui::Id::new(controls::MINIMIZE_ID)));
    let enter = egui::Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert!(frame(&mut panel, vec![enter]));
    assert!(panel.minimized);
    assert!(!frame(&mut panel, vec![]));
}

#[test]
fn escape_dismissing_a_drag_does_not_cancel_the_deferred_decision() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let job = runtime.start_delete(vec!["source/file.txt".into()], true);
    let op = job.operation.clone();
    let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
    wait_for_request(&job.operation);
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![escape()],
            ..Default::default()
        },
        |ui| {
            if ui.input(|input| input.key_pressed(Key::Escape)) {
                assert!(
                    crate::ui::components::drag_move_confirmation_modal::consume_escape(ui.ctx())
                );
                assert!(!ui.input(|input| input.key_pressed(Key::Escape)));
            }
            show(ui.ctx(), &runtime.jobs(), &mut panel);
        },
    );
    let pending = job
        .operation
        .deletion
        .as_ref()
        .unwrap()
        .confirmation
        .pending_info();
    let cancelled = job.operation.progress.is_cancelled();
    job.operation.progress.cancel();
    assert!(!worker.join().unwrap());
    assert!(pending.is_some() && !cancelled);
}

#[test]
fn permanent_consent_requires_a_visible_button_above_the_search_backdrop() {
    for covered in [true, false] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let mut panel = CopyPanelState::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 900.));
        let job = runtime.start_delete(vec!["source/file.txt".into()], true);
        let op = job.operation.clone();
        let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
        wait_for_request(&job.operation);
        let mut draw = |key: Option<Key>, modifiers| {
            let events = key
                .into_iter()
                .map(|key| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                })
                .collect();
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ui| {
                    show_with(
                        ui.ctx(),
                        &runtime.jobs(),
                        &mut panel,
                        !covered,
                        |ui, op, metrics, reveal| card(ui, op, metrics, Default::default(), reveal),
                    );
                    // Reproduce the old occlusion as well as the normal search
                    // handoff where only the middle-layer backdrop remains.
                    let layer = if covered {
                        crate::ui::global_search_overlay::modal_layer_id()
                    } else {
                        egui::LayerId::new(
                            Order::Middle,
                            egui::Id::new("global_search_backdrop_area"),
                        )
                    };
                    egui::Area::new(layer.id)
                        .order(layer.order)
                        .fixed_pos(screen.min)
                        .show(ui.ctx(), |ui| ui.set_min_size(screen.size()));
                },
            );
        };
        for _ in 0..8 {
            draw(None, Modifiers::NONE);
        }
        let focused = || {
            ctx.read_response(ctx.memory(|m| m.focused()).unwrap())
                .unwrap()
        };
        let cancel = focused();
        draw(Some(Key::Tab), Modifiers::SHIFT);
        for _ in 0..3 {
            draw(None, Modifiers::NONE);
        }
        let confirm = focused();
        assert_ne!(cancel.id, confirm.id);
        for button in [cancel, confirm] {
            assert_eq!(button.layer_id.id, egui::Id::new(WINDOW_ID));
            assert_eq!(
                ctx.layer_id_at(button.rect.center()) == Some(button.layer_id),
                !covered
            );
        }
        draw(Some(Key::Enter), Modifiers::NONE);
        let confirmation = &job.operation.deletion.as_ref().unwrap().confirmation;
        let pending = confirmation.pending_info().is_some();
        if pending {
            job.operation.progress.cancel();
        }
        assert_eq!(worker.join().unwrap(), !covered);
        assert_eq!(pending, covered);
    }
}
