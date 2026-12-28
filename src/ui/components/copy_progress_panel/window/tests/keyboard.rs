use super::*;
use crate::infrastructure::delete_engine::confirmation::{ask, tests::wait_for_request, Kind};
use crate::ui::components::copy_progress_panel::card;
use egui::{Event, Key, Modifiers};

pub(super) fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false, // egui derives repeat from the preceding press and release.
        modifiers,
    }
}

#[test]
fn fallback_requires_a_fresh_press_on_the_already_focused_confirmation() {
    for search in [false, true] {
        for together in [false, true] {
            let ctx = context_with_icon_font();
            let runtime = CopyRuntime::default();
            let mut panel = CopyPanelState::default();
            let job = runtime.start_delete(vec!["source/file.txt".into()], false);
            let op = job.operation.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                let first = ask(&op, Kind::RecycleUnavailable, &op.sources);
                let next =
                    first && ask(&op, Kind::RecycleUnavailable, &["source/other.txt".into()]);
                tx.send((first, next)).unwrap();
            });
            let request = wait_for_request(&job.operation);
            let confirmation = &job.operation.deletion.as_ref().unwrap().confirmation;
            let mut draw = |events| {
                let _ = ctx.run_ui(
                    egui::RawInput {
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
                );
            };
            for _ in 0..6 {
                draw(vec![]);
            }
            // Back up from Cancel through the permanent action to its checkbox.
            for _ in 0..2 {
                draw(vec![key(Key::Tab, true, Modifiers::SHIFT)]);
                draw(vec![key(Key::Tab, false, Modifiers::SHIFT)]);
                draw(vec![]);
            }
            let scope = ctx.memory(|m| m.focused()).unwrap();
            let press = |k| key(k, true, Modifiers::NONE);
            let release = |k| key(k, false, Modifiers::NONE);
            if together {
                draw(vec![press(Key::Space), press(Key::Tab)]);
            } else {
                draw(vec![press(Key::Space)]);
                draw(vec![press(Key::Tab)]);
            }
            draw(vec![release(Key::Tab)]);
            assert_ne!(ctx.memory(|m| m.focused()), Some(scope));
            draw(vec![press(Key::Space)]);
            let pending = confirmation.pending_info().map(|(id, _)| id);
            draw(vec![release(Key::Space)]);
            for modifiers in [
                Modifiers::ALT,
                Modifiers::CTRL,
                Modifiers::SHIFT,
                Modifiers::COMMAND,
            ] {
                for k in [Key::Enter, Key::Space] {
                    draw(vec![key(k, true, modifiers), release(k)]);
                    assert_eq!(
                        confirmation.pending_info().map(|(id, _)| id),
                        Some(request.id)
                    );
                }
            }
            if together {
                job.operation.progress.cancel();
            } else {
                draw(vec![press(Key::Enter)]);
            }
            let answers = rx.recv_timeout(std::time::Duration::from_secs(3));
            if answers.is_err() {
                job.operation.progress.cancel();
            }
            worker.join().unwrap();
            assert_eq!(pending, Some(request.id));
            assert_eq!(answers, Ok((!together, !together)));
        }
    }
}

#[test]
fn repeated_space_keeps_the_announced_and_painted_scope_in_sync() {
    use crate::ui::components::copy_progress_panel::presentation::decision_scope;
    let ctx = context_with_icon_font();
    let mut checked = false;
    for step in 0..9 {
        let events = match step {
            3..=5 | 8 => vec![key(Key::Space, true, Modifiers::NONE)],
            6 => vec![key(Key::Space, false, Modifiers::NONE)],
            _ => vec![],
        };
        let output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                let id = ui.make_persistent_id(("decision_scope", 1u64));
                ui.memory_mut(|m| m.request_focus(id));
                checked = decision_scope(ui, 1, "Apply to all").0;
            },
        );
        let painted = output
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, egui::Shape::Path(path) if path.points.len() == 3));
        assert_eq!(checked, (3..8).contains(&step), "frame {step}");
        assert_eq!(painted, checked, "frame {step}");
        for event in output.platform_output.events {
            let info = event.widget_info();
            if info.typ == egui::WidgetType::Checkbox {
                assert_eq!(info.selected, Some(checked), "frame {step}");
            }
        }
    }
}

#[test]
fn short_viewports_reveal_cancel_and_allow_keyboard_cancellation() {
    for size in [egui::vec2(640., 360.), egui::vec2(400., 260.)] {
        for activation in [Key::Enter, Key::Escape] {
            let ctx = context_with_icon_font();
            let runtime = CopyRuntime::default();
            let mut panel = CopyPanelState::default();
            let paths = (0..20)
                .map(|i| format!("source/file-{i}.txt").into())
                .collect();
            let job = runtime.start_delete(paths, true);
            let op = job.operation.clone();
            let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
            wait_for_request(&job.operation);
            for _ in 0..8 {
                draw(&ctx, &runtime, &mut panel, size);
            }
            let texts = draw(&ctx, &runtime, &mut panel, size);
            let focused = ctx
                .read_response(ctx.memory(|m| m.focused()).unwrap())
                .unwrap();
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events: vec![key(activation, true, Modifiers::NONE)],
                    ..Default::default()
                },
                |ui| {
                    show(ui.ctx(), &runtime.jobs(), &mut panel);
                },
            );
            let cancelled = job.operation.progress.is_cancelled();
            job.operation.progress.cancel();
            assert!(!worker.join().unwrap());
            assert!(
                texts
                    .iter()
                    .any(|text| text.value == t!("copy_engine.cancel")
                        && text.clip.contains_rect(text.rect)
                        && focused.rect.contains(text.rect.center())),
                "{size:?}: {focused:?}"
            );
            for label in [
                t!("operation_ui.bypass"),
                t!("delete_engine.confirm_permanent"),
            ] {
                assert!(
                    texts
                        .iter()
                        .any(|text| text.value == label && text.clip.contains_rect(text.rect)),
                    "{size:?}: clipped {label}, visible: {:?}",
                    texts
                        .iter()
                        .filter(|text| text.clip.contains_rect(text.rect))
                        .map(|text| (&text.value, text.rect, text.clip))
                        .collect::<Vec<_>>()
                );
            }
            assert!(cancelled, "{size:?} {activation:?}");
        }
    }
}

#[test]
fn covered_or_repeating_enter_cannot_toggle_pause_or_resume() {
    use mtt_copy_engine::PauseState;
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let job = runtime.start(vec!["source/file.txt".into()], "target".into());
    let size = egui::vec2(960., 720.);
    for _ in 0..6 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    let texts = draw(&ctx, &runtime, &mut panel, size);
    let pause = texts
        .iter()
        .find(|text| text.value == t!("copy_engine.pause"))
        .unwrap()
        .rect
        .center();
    let mut frame = |covered, events| {
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| {
                if covered {
                    egui::Area::new(egui::Id::new("cover"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::Pos2::ZERO)
                        .show(ui.ctx(), |ui| ui.set_min_size(size));
                }
                show(ui.ctx(), &runtime.jobs(), &mut panel);
            },
        );
        job.operation.progress.pause_state()
    };
    let focus = || {
        ctx.memory(|m| m.focused())
            .and_then(|id| ctx.read_response(id))
            .unwrap()
    };
    ctx.memory_mut(|m| m.request_focus(egui::Id::new(controls::MINIMIZE_ID)));
    for _ in 0..12 {
        frame(
            false,
            vec![
                key(Key::Tab, true, Modifiers::NONE),
                key(Key::Tab, false, Modifiers::NONE),
            ],
        );
        if focus().rect.contains(pause) {
            break;
        }
    }
    assert!(focus().rect.contains(pause));
    let enter = |pressed| key(Key::Enter, pressed, Modifiers::NONE);
    for (current, next) in [
        (PauseState::Running, PauseState::Paused),
        (PauseState::Paused, PauseState::Running),
    ] {
        for _ in 0..4 {
            frame(true, vec![]);
        }
        assert_ne!(ctx.layer_id_at(pause), Some(focus().layer_id));
        assert_eq!(frame(true, vec![enter(true), enter(false)]), current);
        for _ in 0..4 {
            frame(false, vec![]);
        }
        assert_eq!(frame(false, vec![enter(true)]), next);
        assert_eq!(frame(false, vec![enter(true), enter(false)]), next);
    }
}

#[test]
fn a_foreground_window_blocks_enter_and_escape_on_the_underlying_cancel() {
    for activation in [Key::Enter, Key::Escape] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let mut panel = CopyPanelState::default();
        let job = runtime.start_delete(vec!["source/file.txt".into()], true);
        let op = job.operation.clone();
        let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
        wait_for_request(&job.operation);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100., 800.));
        for step in 0..12 {
            let mut input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            if step == 11 {
                input.events.push(key(activation, true, Modifiers::NONE));
            }
            let _ = ctx.run_ui(input, |ui| {
                if step >= 6 {
                    egui::Area::new(egui::Id::new("cover"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(screen.min)
                        .show(ui.ctx(), |ui| ui.set_min_size(screen.size()));
                }
                show(ui.ctx(), &runtime.jobs(), &mut panel);
            });
            if step == 10 {
                let focused = ctx
                    .read_response(ctx.memory(|m| m.focused()).unwrap())
                    .unwrap();
                assert_eq!(focused.layer_id.id, egui::Id::new(WINDOW_ID));
                assert_ne!(
                    ctx.layer_id_at(focused.rect.center()),
                    Some(focused.layer_id)
                );
            }
        }
        let cancelled = job.operation.progress.is_cancelled();
        job.operation.progress.cancel();
        assert!(!worker.join().unwrap());
        assert!(!cancelled, "{activation:?}");
    }
}
