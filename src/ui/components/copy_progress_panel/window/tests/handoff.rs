use super::keyboard::key;
use super::*;
use crate::app::operations::navigation::keyboard::{
    process_grid_keyboard_input, process_list_keyboard_input,
};
use crate::infrastructure::delete_engine::confirmation::{ask, tests::wait_for_request, Kind};
use crate::ui::components::copy_progress_panel::{card, filter_held_keys};
use egui::{Event, Key, Modifiers};

fn input(ctx: &egui::Context, events: Vec<Event>) -> egui::RawInput {
    let mut raw = egui::RawInput {
        events,
        ..Default::default()
    };
    filter_held_keys(ctx, &mut raw);
    raw
}

#[test]
fn revealing_a_decision_waits_for_the_inline_rename_to_finish() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let job = runtime.start_delete(vec!["source/file.txt".into()], true);
    let op = job.operation.clone();
    let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
    wait_for_request(&job.operation);
    let mut draft = String::from("draft.txt");
    let mut lost_focus = false;
    for step in 0..14 {
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            if step < 10 {
                let edit =
                    ui.add(egui::TextEdit::singleline(&mut draft).id_source("rename_input_list"));
                if step == 0 {
                    edit.request_focus();
                }
                lost_focus |= edit.lost_focus();
                if step == 9 {
                    edit.surrender_focus();
                }
            }
            if step >= 3 {
                show(ui.ctx(), &runtime.jobs(), &mut panel);
            }
        });
        if (3..9).contains(&step) {
            assert!(ctx.text_edit_focused());
            assert!(panel.revealed_decision.is_some());
        }
    }
    let _ = ctx.run_ui(
        input(&ctx, vec![key(Key::Enter, true, Modifiers::NONE)]),
        |ui| {
            show(ui.ctx(), &runtime.jobs(), &mut panel);
        },
    );
    let cancelled = job.operation.progress.is_cancelled();
    job.operation.progress.cancel();
    assert!(!worker.join().unwrap());
    assert!(!lost_focus);
    assert!(cancelled);
}

#[test]
fn holding_escape_cancels_only_one_decision_and_keeps_focus_on_the_next() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let first = runtime.start_delete(vec!["source/first.txt".into()], false);
    let last = runtime.start_delete(vec!["source/last.txt".into()], true);
    let mut workers = Vec::new();
    for (job, kind) in [(&first, Kind::Recycle), (&last, Kind::Permanent)] {
        let op = job.operation.clone();
        workers.push(std::thread::spawn(move || ask(&op, kind, &op.sources)));
        wait_for_request(&job.operation);
    }
    let mut frame = |events| {
        let _ = ctx.run_ui(input(&ctx, events), |ui| {
            show(ui.ctx(), &runtime.jobs(), &mut panel);
        });
    };
    for _ in 0..8 {
        frame(vec![]);
    }
    let escape = |pressed| key(Key::Escape, pressed, Modifiers::NONE);
    frame(vec![escape(true)]);
    for _ in 0..6 {
        frame(vec![escape(true)]);
    }
    let after_hold = [
        first.operation.progress.is_cancelled(),
        last.operation.progress.is_cancelled(),
    ];
    frame(vec![escape(false), escape(true)]);
    let after_release = first.operation.progress.is_cancelled();
    first.operation.progress.cancel();
    last.operation.progress.cancel();
    for worker in workers {
        assert!(!worker.join().unwrap());
    }
    assert_eq!(after_hold, [false, true]);
    assert!(after_release);
}

#[test]
fn holding_enter_after_minimizing_does_not_open_the_selected_file() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let _job = runtime.start(vec!["source/file.txt".into()], "target".into());
    let enter = |pressed| key(Key::Enter, pressed, Modifiers::NONE);
    for step in 0..14 {
        if step == 6 {
            ctx.memory_mut(|m| m.request_focus(egui::Id::new(controls::MINIMIZE_ID)));
        }
        let events = match step {
            7..=11 => vec![enter(true)],
            12 => vec![enter(false)],
            13 => vec![enter(true)],
            _ => vec![],
        };
        let _ = ctx.run_ui(input(&ctx, events), |ui| {
            for nav in [
                process_grid_keyboard_input(ui, Some(1), 20, 3, 96., 480., None),
                process_list_keyboard_input(ui, Some(1), 20, 24., 480., None),
            ] {
                assert_eq!(nav.enter_pressed, step == 13, "frame {step}");
            }
            show(ui.ctx(), &runtime.jobs(), &mut panel);
        });
    }
    assert!(panel.minimized);
}

#[test]
fn holding_a_decision_key_does_not_reach_restored_search_or_its_editor() {
    for (activation, simultaneous) in [
        (Key::Space, None),
        (Key::Escape, None),
        (Key::Enter, None),
        (Key::Space, Some(Key::Enter)),
        (Key::Enter, Some(Key::Space)),
    ] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let mut panel = CopyPanelState::default();
        let job = runtime.start_delete(vec!["source/file.txt".into()], true);
        let op = job.operation.clone();
        let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
        wait_for_request(&job.operation);
        let mut text = String::new();
        let id = egui::Id::new("search_editor");
        for step in 0..16 {
            let mut events = Vec::new();
            if let Some(first) = simultaneous {
                if step == 7 {
                    events.push(key(first, true, Modifiers::NONE));
                    if first == Key::Space {
                        events.push(Event::Text(" ".into()));
                    }
                } else if step == 8 {
                    events.push(key(first, false, Modifiers::NONE));
                }
            }
            if (7..=13).contains(&step) {
                events.push(key(activation, true, Modifiers::NONE));
                if activation == Key::Space {
                    events.push(Event::Text(" ".into()));
                }
            }
            if step == 11 {
                events.push(Event::Text("a".into()));
            }
            if step == 14 {
                events.push(key(activation, false, Modifiers::NONE));
                events.push(key(Key::Space, true, Modifiers::NONE));
                events.push(Event::Text(" ".into()));
            }
            let _ = ctx.run_ui(input(&ctx, events), |ui| {
                let output = show_with(
                    ui.ctx(),
                    &runtime.jobs(),
                    &mut panel,
                    true,
                    |ui, job, m, reveal| card(ui, job, m, Default::default(), reveal),
                );
                if !output.over_search {
                    if step < 14 {
                        assert!(!ui.input(|i| i.key_pressed(activation)));
                    }
                    ui.memory_mut(|m| m.request_focus(id));
                    ui.add(egui::TextEdit::singleline(&mut text).id(id));
                }
            });
        }
        let cancelled = job.operation.progress.is_cancelled();
        job.operation.progress.cancel();
        assert!(!worker.join().unwrap());
        assert!(cancelled, "{activation:?}");
        assert_eq!(text, "a ", "{activation:?}");
    }
}

#[test]
fn escape_closing_a_tag_cascade_does_not_answer_the_focused_deletion() {
    use crate::ui::components::tag_cascade_modal;
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let job = runtime.start_delete(vec!["source/file.txt".into()], true);
    let op = job.operation.clone();
    let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
    let request = wait_for_request(&job.operation);
    for _ in 0..8 {
        draw(&ctx, &runtime, &mut panel, egui::vec2(1100., 900.));
    }
    let mut answer = None;
    let escape = key(Key::Escape, true, Modifiers::NONE);
    let _ = ctx.run_ui(input(&ctx, vec![escape]), |ui| {
        if answer.is_none() {
            answer = tag_cascade_modal::show(ui.ctx(), "Tag", 1);
        }
        show(ui.ctx(), &runtime.jobs(), &mut panel);
    });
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
    assert_eq!(answer, Some(false));
    assert_eq!(pending, Some((request.id, Kind::Permanent)));
    assert!(!cancelled);
}

#[test]
fn leaving_search_while_a_decision_is_pending_returns_focus_to_cancel() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let job = runtime.start_delete(vec!["source/file.txt".into()], true);
    let op = job.operation.clone();
    let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
    wait_for_request(&job.operation);
    let mut leaked = false;
    for step in 0..16 {
        let events = match step {
            8 => vec![key(Key::F, true, Modifiers::CTRL | Modifiers::SHIFT)],
            9 => vec![key(Key::F, false, Modifiers::NONE)],
            15 => vec![key(Key::Enter, true, Modifiers::NONE)],
            _ => vec![],
        };
        let _ = ctx.run_ui(input(&ctx, events), |ui| {
            if step >= 8 {
                leaked |=
                    process_list_keyboard_input(ui, Some(1), 20, 24., 480., None).enter_pressed;
            }
            show_with(
                ui.ctx(),
                &runtime.jobs(),
                &mut panel,
                step < 8,
                |ui, job, m, reveal| card(ui, job, m, Default::default(), reveal),
            );
        });
    }
    let cancelled = job.operation.progress.is_cancelled();
    job.operation.progress.cancel();
    assert!(!worker.join().unwrap());
    assert!(cancelled && !leaked);
}

#[test]
fn escape_wins_over_simultaneous_enter_before_file_navigation() {
    for reversed in [false, true] {
        let ctx = context_with_icon_font();
        let runtime = CopyRuntime::default();
        let mut panel = CopyPanelState::default();
        let job = runtime.start_delete(vec!["source/file.txt".into()], true);
        let op = job.operation.clone();
        let worker = std::thread::spawn(move || ask(&op, Kind::Permanent, &op.sources));
        wait_for_request(&job.operation);
        let mut opened = Vec::new();
        let enter = |pressed| key(Key::Enter, pressed, Modifiers::NONE);
        for step in 0..14 {
            let events = match step {
                8 => {
                    let mut keys = vec![key(Key::Escape, true, Modifiers::NONE), enter(true)];
                    if reversed {
                        keys.reverse();
                    }
                    keys
                }
                9..=11 | 13 => vec![enter(true)],
                12 => vec![enter(false), key(Key::Escape, false, Modifiers::NONE)],
                _ => vec![],
            };
            let _ = ctx.run_ui(input(&ctx, events), |ui| {
                for nav in [
                    process_list_keyboard_input(ui, Some(1), 20, 24., 480., None),
                    process_grid_keyboard_input(ui, Some(1), 20, 3, 96., 480., None),
                ] {
                    if nav.enter_pressed {
                        opened.push(step);
                    }
                }
                show(ui.ctx(), &runtime.jobs(), &mut panel);
            });
        }
        let cancelled = job.operation.progress.is_cancelled();
        job.operation.progress.cancel();
        assert!(!worker.join().unwrap());
        assert!(cancelled);
        assert_eq!(opened, [13, 13]);
    }
}

#[test]
fn holding_enter_on_more_details_keeps_focus_and_does_not_open_a_file() {
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let mut panel = CopyPanelState::default();
    let job = runtime.start(vec!["source/file.txt".into()], "target".into());
    job.operation
        .progress
        .copying
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let size = egui::vec2(1100., 900.);
    for _ in 0..8 {
        draw(&ctx, &runtime, &mut panel, size);
    }
    let more = draw(&ctx, &runtime, &mut panel, size)
        .into_iter()
        .find(|text| text.value == t!("operation_ui.more"))
        .unwrap();
    ctx.memory_mut(|m| m.request_focus(egui::Id::new(controls::MINIMIZE_ID)));
    let focused = || {
        ctx.memory(|m| m.focused())
            .and_then(|id| ctx.read_response(id))
            .unwrap()
    };
    let mut frame = |events| {
        let mut raw = input(&ctx, events);
        raw.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
        let _ = ctx.run_ui(raw, |ui| {
            assert!(!process_list_keyboard_input(ui, Some(1), 20, 24., 480., None).enter_pressed);
            assert!(
                !process_grid_keyboard_input(ui, Some(1), 20, 3, 96., 480., None).enter_pressed
            );
            show(ui.ctx(), &runtime.jobs(), &mut panel);
        });
    };
    for _ in 0..12 {
        frame(vec![
            key(Key::Tab, true, Modifiers::NONE),
            key(Key::Tab, false, Modifiers::NONE),
        ]);
        if focused().rect.contains(more.rect.center()) {
            break;
        }
    }
    assert!(focused().rect.contains(more.rect.center()));
    let id = focused().id;
    for _ in 0..6 {
        frame(vec![key(Key::Enter, true, Modifiers::NONE)]);
    }
    assert_eq!(focused().id, id);
    let texts = draw(&ctx, &runtime, &mut panel, size);
    assert!(texts
        .iter()
        .any(|text| text.value == t!("operation_ui.less")
            && focused().rect.contains(text.rect.center())));
}
