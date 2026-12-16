use super::*;
use crate::infrastructure::delete_engine::confirmation::{ask, tests::wait_for_request, Kind};

fn center(shape: &egui::epaint::Shape, label: &str) -> Option<egui::Pos2> {
    match shape {
        egui::epaint::Shape::Text(text) if text.galley.job.text == label => {
            Some(text.galley.rect.translate(text.pos.to_vec2()).center())
        }
        egui::epaint::Shape::Vec(shapes) => {
            shapes.iter().rev().find_map(|shape| center(shape, label))
        }
        _ => None,
    }
}

fn run_case(scale: f32, apply_to_all: bool, allow: bool, cycle_layout: bool) {
    let ctx = context_with_icon_font();
    crate::ui::interface_scale::apply(&ctx, scale);
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec![PathBuf::from("source/file.txt")], false);
    let operation = job.operation.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        for _ in 0..2 {
            let answer = ask(&operation, Kind::RecycleUnavailable, &operation.sources);
            let _ = sender.send(answer);
        }
    });
    let request = wait_for_request(&job.operation);
    let mut panel = CopyPanelState::default();
    let mut draw = |events| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 1000.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                super::super::super::window::show(ui.ctx(), &runtime.jobs(), &mut panel);
            },
        )
    };
    for _ in 0..8 {
        draw(vec![]);
    }
    let point = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| {
                center(&shape.shape, label).filter(|pos| shape.clip_rect.contains(*pos))
            })
            .expect("Confirmation control must be visible")
    };
    let click = |position, pressed| {
        vec![
            egui::Event::PointerMoved(position),
            egui::Event::PointerButton {
                pos: position,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    let output = draw(vec![]);
    let checkbox = point(&output, &t!("delete_engine.apply_to_remaining"));
    if apply_to_all || cycle_layout {
        draw(click(checkbox, true));
        draw(click(checkbox, false));
    }
    if cycle_layout {
        // Check in the single-job view, uncheck while another job is visible,
        // then confirm back in the single-job view.
        let other = runtime.start(vec!["source/other.txt".into()], "target".into());
        for _ in 0..6 {
            draw(vec![]);
        }
        let checkbox = point(&draw(vec![]), &t!("delete_engine.apply_to_remaining"));
        draw(click(checkbox, true));
        draw(click(checkbox, false));
        other.operation.close();
        for _ in 0..6 {
            draw(vec![]);
        }
    }
    let output = draw(vec![]);
    let action = point(
        &output,
        &if allow {
            t!("delete_engine.confirm_permanent")
        } else {
            t!("copy_engine.cancel")
        },
    );
    if allow {
        draw(click(action, true));
        draw(click(action, false));
    } else {
        // Esc must still cancel when focus is on the newly added checkbox.
        draw(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    let first = receiver.recv_timeout(std::time::Duration::from_secs(3));
    if first.is_err() {
        job.operation.progress.cancel();
    }
    if allow && !apply_to_all && first == Ok(true) {
        let next = wait_for_request(&job.operation);
        assert_ne!(
            request.id, next.id,
            "Unchecked scope must require a new confirmation"
        );
        job.operation
            .deletion
            .as_ref()
            .unwrap()
            .confirmation
            .respond(next.id, false);
    }
    let second = receiver.recv_timeout(std::time::Duration::from_secs(3));
    if second.is_err() {
        job.operation.progress.cancel();
    }
    worker.join().unwrap();
    assert_eq!(
        first,
        Ok(allow),
        "First answer: scale={scale}, scope={apply_to_all}, allow={allow}"
    );
    assert_eq!(
        second,
        Ok(allow && apply_to_all),
        "Second answer: scale={scale}, scope={apply_to_all}, allow={allow}"
    );
    assert_eq!(job.operation.progress.is_cancelled(), !allow);
}

#[test]
fn fallback_checkbox_is_unchecked_by_default_and_requires_an_explicit_click() {
    for scale in [1.0, 2.0] {
        run_case(scale, false, true, false);
        run_case(scale, true, true, false);
        run_case(scale, true, false, false);
    }
}

#[test]
fn returning_to_one_job_never_restores_a_revoked_fallback_authorization() {
    for scale in [1.0, 2.0] {
        run_case(scale, false, true, true);
    }
}

#[test]
fn space_on_a_clipped_checkbox_cannot_authorize_the_next_permanent_deletion() {
    use egui::{Key, Modifiers};
    let ctx = context_with_icon_font();
    let runtime = CopyRuntime::default();
    let job = runtime.start_delete(vec!["source/file.txt".into()], false);
    let op = job.operation.clone();
    let worker = std::thread::spawn(move || {
        let first = ask(&op, Kind::RecycleUnavailable, &op.sources);
        let second = ask(&op, Kind::RecycleUnavailable, &op.sources);
        (first, second)
    });
    let request = wait_for_request(&job.operation);
    let draw = |reveal, top, events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(520.);
                let mut clip = ui.clip_rect();
                clip.min.y = top;
                ui.set_clip_rect(clip);
                super::super::confirmation::render(
                    ui,
                    &job.operation,
                    &request,
                    Default::default(),
                    reveal,
                );
            },
        )
    };
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    draw(true, 0., vec![]);
    for _ in 0..2 {
        draw(false, 0., vec![key(Key::Tab, Modifiers::SHIFT)]);
        draw(false, 0., vec![]);
    }
    let checkbox = ctx
        .read_response(ctx.memory(|m| m.focused()).unwrap())
        .unwrap();
    let label = t!("delete_engine.apply_to_remaining");
    let output = draw(false, 0., vec![]);
    assert!(output
        .shapes
        .iter()
        .any(|shape| { center(&shape.shape, &label).is_some_and(|p| checkbox.rect.contains(p)) }));
    let top = checkbox.rect.bottom() + 1.;
    let output = draw(false, top, vec![key(Key::Space, Modifiers::NONE)]);
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| {
            center(&shape.shape, &t!("delete_engine.confirm_permanent"))
                .filter(|pos| shape.clip_rect.contains(*pos))
        })
        .unwrap();
    let click = |top| {
        for pressed in [true, false] {
            draw(
                false,
                top,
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
    click(top);
    let confirmation = &job.operation.deletion.as_ref().unwrap().confirmation;
    assert_eq!(confirmation.pending_info().unwrap().0, request.id);
    draw(false, 0., vec![]);
    click(0.);
    let next = wait_for_request(&job.operation);
    confirmation.respond(next.id, false);
    assert_eq!(worker.join().unwrap(), (true, false));
    assert_ne!(request.id, next.id);
}
