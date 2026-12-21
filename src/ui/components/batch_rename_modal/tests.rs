use super::*;
use eframe::egui::{pos2, vec2, Rect, Shape};
use rust_i18n::t;
use std::path::PathBuf;

#[test]
fn preview_names_share_a_row_and_actions_stay_visible_in_short_windows() {
    for size in [vec2(1000.0, 700.0), vec2(400.0, 260.0)] {
        let ctx = settings_ui::context_with_icon_font();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let screen = Rect::from_min_size(pos2(0.0, 0.0), size);
        let dir = tempfile::tempdir().unwrap();
        let mut state = BatchRenameState::new(
            (0..250)
                .map(|index| {
                    let path = dir.path().join(format!("sample-{index}.txt"));
                    std::fs::File::create(&path).unwrap();
                    path
                })
                .collect(),
        );
        state.name_template = "generated".into();
        let rows = state.compute_preview();
        for frame in 0..5 {
            let row = if frame == 4 {
                state.scroll_to_row = Some(100);
                &rows[100]
            } else {
                &rows[0]
            };
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    layout::window(ui.ctx(), frame == 0).show(ui.ctx(), |ui| {
                        contents(
                            ui,
                            &mut state,
                            &rows,
                            frame == 0,
                            false,
                            false,
                            |_, name| name,
                        );
                    });
                },
            );
            if frame < 2 {
                continue;
            }
            let visible_text = |name: &str, min_x: f32| {
                output.shapes.iter().find_map(|shape| {
                    let Shape::Text(text) = &shape.shape else {
                        return None;
                    };
                    (text.galley.text() == name
                        && text.pos.x >= min_x
                        && shape.clip_rect.contains(text.pos))
                    .then_some(text.pos)
                })
            };
            let original = visible_text(&row.old_name, 0.0).unwrap_or_else(|| {
                let painted_names: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        let Shape::Text(text) = &shape.shape else {
                            return None;
                        };
                        text.galley.text().starts_with("sample-").then_some((
                            text.galley.text(),
                            text.pos,
                            shape.clip_rect,
                        ))
                    })
                    .collect();
                panic!(
                    "missing {} at {size:?}, frame {frame}: {painted_names:?}",
                    row.old_name
                );
            });
            let preview = visible_text(&row.new_name, original.x).expect("new name");
            let cancel = visible_text(&t!("batch_rename.btn_cancel"), 0.0).expect("cancel action");
            let submit = visible_text(&t!("batch_rename.btn_rename", count = rows.len()), 0.0)
                .expect("rename action");
            let header =
                visible_text(&t!("batch_rename.col_original"), 0.0).expect("column header");
            assert!((original.y - preview.y).abs() <= 1.0);
            assert!(original.x < preview.x && preview.y < cancel.y && preview.y < submit.y);
            assert!(screen.contains(cancel) && screen.contains(submit));
            assert!(header.y < original.y);
            assert!(visible_text(&rows.last().unwrap().old_name, 0.0).is_none());
        }
    }
}

#[test]
fn individual_editor_shows_the_effective_filename_without_hovering() {
    let ctx = settings_ui::context_with_icon_font();
    let source = PathBuf::from("original.lnk");
    let mut state = BatchRenameState::new(vec![source.clone()]);
    state.edit_individually = true;
    state
        .individual_names
        .insert(source.clone(), "project".into());
    let rows = [PreviewRow {
        source,
        old_name: "original.lnk".into(),
        new_name: "project.lnk".into(),
        status: crate::app::batch_rename::PreviewStatus::Ready,
    }];
    let output = ctx.run_ui(egui::RawInput::default(), |ui| {
        preview::render(ui, &mut state, &rows, false, false);
    });
    let visible = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| {
                let Shape::Text(text) = &shape.shape else {
                    return None;
                };
                (text.galley.text() == label && shape.clip_rect.contains(text.pos))
                    .then_some(text.pos)
            })
            .expect(label)
    };
    let typed = visible("project");
    let effective = visible("project.lnk");
    assert!(effective.y > typed.y);
}

#[test]
fn narrow_footer_keeps_all_validation_states_reachable_and_esc_closes_only_the_menu() {
    use crate::app::batch_rename::PreviewStatus;

    let ctx = settings_ui::context_with_icon_font();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    let rows = [
        PreviewStatus::Ready,
        PreviewStatus::Duplicate,
        PreviewStatus::SourceUnavailable,
        PreviewStatus::PathTooLong,
        PreviewStatus::NoChanges,
        PreviewStatus::TimedOut,
        PreviewStatus::CheckNotStarted,
    ]
    .map(|status| PreviewRow {
        source: "file.txt".into(),
        old_name: "file.txt".into(),
        new_name: "new.txt".into(),
        status,
    });
    let summary = validation::Summary::from_rows(&rows);
    let cancel_dialog = std::cell::Cell::new(false);
    let render = |events| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(420.0, 260.0))),
                events,
                ..Default::default()
            },
            |ui| {
                cancel_dialog.set(escape_cancels_dialog(ui.ctx(), false));
                ui.allocate_ui(vec2(300.0, 40.0), |ui| {
                    layout::footer(ui, &summary, false, false, false);
                });
            },
        )
    };
    let find = |output: &egui::FullOutput, label: &str| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            Shape::Text(text)
                if text.galley.text() == label && shape.clip_rect.contains(text.pos) =>
            {
                Some(text.pos)
            }
            _ => None,
        })
    };
    let _ = render(vec![]);
    let initial = render(vec![]);
    let menu = find(&initial, &t!("batch_rename.status")).expect("overflow menu");
    assert!(find(&initial, &t!("batch_rename.btn_cancel")).is_some());
    assert!(find(&initial, &t!("batch_rename.btn_rename_one")).is_some());

    let click = |pressed| egui::Event::PointerButton {
        pos: menu + vec2(2.0, 2.0),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = render(vec![
        egui::Event::PointerMoved(menu + vec2(2.0, 2.0)),
        click(true),
    ]);
    let _ = render(vec![click(false)]);
    let opened = render(vec![]);
    for title in [
        t!("batch_rename.ready"),
        t!("batch_rename.conflict"),
        t!("batch_rename.source_unavailable"),
        t!("batch_rename.invalid"),
        t!("batch_rename.unchanged"),
        t!("batch_rename.unchecked"),
        t!("batch_rename.check_not_started"),
    ] {
        assert!(
            find(&opened, &format!("{title} · 1")).is_some(),
            "missing {title}"
        );
    }

    let escape = |pressed, repeat| egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed,
        repeat,
        modifiers: egui::Modifiers::NONE,
    };
    assert!(egui::Popup::is_any_open(&ctx));
    let _ = render(vec![escape(true, false)]);
    assert!(
        !cancel_dialog.get(),
        "the first Escape belongs to the status menu"
    );
    assert!(!egui::Popup::is_any_open(&ctx));
    let _ = render(vec![escape(true, true)]);
    assert!(
        !cancel_dialog.get(),
        "holding Escape must not also close the dialog"
    );
    let _ = render(vec![escape(false, false)]);
    let _ = render(vec![escape(true, false)]);
    assert!(
        cancel_dialog.get(),
        "a fresh Escape cancels the dialog when no popup is open"
    );
}

/// Focuses a text field, then presses Escape twice. Returns whether each
/// press closed the dialog. The field is inside the dialog's layer or in the
/// main window behind it.
fn escape_presses_with_field(in_dialog: bool) -> [bool; 2] {
    let ctx = egui::Context::default();
    let field = egui::Id::new("name_field");
    let mut text = String::from("file.txt");
    let mut editing_text = false;
    let mut render = |events| {
        let mut cancel = false;
        let mut dialog = None;
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                cancel = escape_cancels_dialog(ui.ctx(), editing_text);
                if !in_dialog {
                    ui.add(egui::TextEdit::singleline(&mut text).id(field));
                }
                let area = egui::Area::new(egui::Id::new("dialog")).show(ui.ctx(), |ui| {
                    if in_dialog {
                        ui.add(egui::TextEdit::singleline(&mut text).id(field));
                    }
                });
                dialog = Some(area.response.layer_id);
            },
        );
        editing_text = text_field_focused_in(&ctx, dialog.unwrap());
        cancel
    };
    let escape = |pressed| egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = render(vec![]);
    ctx.memory_mut(|memory| memory.request_focus(field));
    let _ = render(vec![]);
    assert!(ctx.text_edit_focused());

    let first = render(vec![escape(true)]);
    assert!(!ctx.text_edit_focused());
    let _ = render(vec![escape(false)]);
    [first, render(vec![escape(true)])]
}

#[test]
fn escape_in_a_name_field_leaves_the_field_before_closing_the_dialog() {
    assert_eq!(escape_presses_with_field(true), [false, true]);
}

#[test]
fn a_focused_field_behind_the_dialog_does_not_delay_closing() {
    assert_eq!(escape_presses_with_field(false), [true, true]);
}

#[test]
fn each_method_shows_its_fields_and_example() {
    use crate::app::batch_rename::RenameMethod;

    let ctx = settings_ui::context_with_icon_font();
    let mut state = BatchRenameState::new(vec![
        PathBuf::from(r"C:\folder\clip 03.04.2024.mp4"),
        PathBuf::from(r"C:\folder\other.mp4"),
    ]);
    state.replace.find = "(".into();
    state.replace.use_regex = true;
    let cases = [
        (
            RenameMethod::Template,
            t!("batch_rename.base_name"),
            "clip 03.04.2024 (1).mp4",
        ),
        (
            RenameMethod::Replace,
            t!("batch_rename.regex_invalid"),
            "clip 03.04.2024.mp4",
        ),
        (
            RenameMethod::Renumber,
            t!("batch_rename.numbering"),
            "clip 01.04.2024.mp4",
        ),
        (
            RenameMethod::Dates,
            t!("batch_rename.date_order"),
            "clip 2024-04-03.mp4",
        ),
    ];
    for (method, field, example) in cases {
        state.method = method;
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            parameters::render(ui, &mut state, true, |_, name| name);
        });
        let painted = |label: &str| {
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, Shape::Text(text)
                    if text.galley.text() == label.trim_end_matches(':'))
            })
        };
        assert!(painted(&field), "{method:?} field {field}");
        assert!(painted(example), "{method:?} example {example}");
    }
}
