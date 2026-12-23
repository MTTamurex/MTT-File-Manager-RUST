use super::*;
use crate::app::shortcuts::ShortcutEditorState;
use rust_i18n::t;

mod video;

fn frame(
    ctx: &egui::Context,
    section: &mut SettingsSection,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1024.0, 768.0),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            ui.set_width(SIDEBAR_WIDTH);
            render_settings_sidebar(ui, section);
        },
    )
}

fn click_label(ctx: &egui::Context, section: &mut SettingsSection, label: &str) {
    let output = frame(ctx, section, vec![]);
    let position = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("settings section must be visible in the sidebar");
    for pressed in [true, false] {
        frame(
            ctx,
            section,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

#[test]
fn appearance_has_its_own_settings_navigation_entry() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut section = SettingsSection::General;
    click_label(&ctx, &mut section, &t!("settings.appearance"));
    assert_eq!(section, SettingsSection::Appearance);
    click_label(&ctx, &mut section, &t!("settings.general"));
    assert_eq!(section, SettingsSection::General);
}

#[test]
fn file_browsing_and_file_operations_have_their_own_settings_navigation_entries() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut section = SettingsSection::General;
    click_label(&ctx, &mut section, &t!("settings.file_browsing"));
    assert_eq!(section, SettingsSection::FileBrowsing);
    click_label(&ctx, &mut section, &t!("settings.file_operations"));
    assert_eq!(section, SettingsSection::FileOperations);
}

#[test]
fn indexing_has_its_own_settings_navigation_entry() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let mut section = SettingsSection::General;
    click_label(&ctx, &mut section, &t!("settings.indexing"));
    assert_eq!(section, SettingsSection::Indexing);
}

#[test]
fn opening_settings_blocks_the_focused_command_or_file_immediately() {
    for hidden in [false, true] {
        let ctx = egui::Context::default();
        background_control(&ctx, hidden, false, vec![]).request_focus();
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let response = background_control(&ctx, hidden, true, vec![enter]);
        assert!(!response.clicked(), "hidden: {hidden}");
        assert!(!response.has_focus());
    }
}

#[test]
fn settings_block_accessible_clicks_on_commands_and_files_until_closed() {
    for hidden in [false, true] {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let control = background_control(&ctx, hidden, false, vec![]);
        let click = egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: control.id.accesskit_id(),
            data: None,
        });
        background_control(&ctx, hidden, true, vec![]);
        let covered = background_control(&ctx, hidden, true, vec![click.clone()]);
        assert!(!covered.clicked(), "hidden: {hidden}");
        assert!(!covered.enabled());
        background_control(&ctx, hidden, false, vec![]);
        assert!(background_control(&ctx, hidden, false, vec![click]).clicked());
    }
}

fn background_control(
    ctx: &egui::Context,
    hidden: bool,
    settings_open: bool,
    events: Vec<egui::Event>,
) -> egui::Response {
    let mut control = None;
    let input = egui::RawInput {
        events,
        ..Default::default()
    };
    let _ = ctx.run_ui(input, |ui| {
        let opacity = ui.opacity();
        let pending = settings_open.then(|| disable_background(ui));
        assert_eq!(ui.opacity(), opacity);
        if !hidden {
            egui::Panel::top("secondary_nav_bar").show(ui, |ui| {
                control = Some(ui.button("Command"));
            });
        }
        if settings_open {
            assert!(!render_settings_backdrop(ui.ctx()));
        }
        if hidden {
            control = Some(ui.button("File"));
        }
        if let Some(input) = pending {
            input.restore(ui.ctx());
        }
    });
    control.unwrap()
}

#[test]
fn tab_and_space_reach_the_settings_switch_without_triggering_background_actions() {
    use crate::ui::components::settings_ui::toggle_switch;

    for initially_hidden in [false, true] {
        let ctx = egui::Context::default();
        let mut hidden = initially_hidden;
        let mut editor = ShortcutEditorState::default();
        for key in [
            None,
            None,
            Some(egui::Key::Tab),
            Some(egui::Key::Space),
            Some(egui::Key::Escape),
        ] {
            let mut input = egui::RawInput::default();
            if let Some(key) = key {
                input.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let _ = ctx.run_ui(input, |ui| {
                let pending = disable_background(ui);
                if !hidden {
                    assert!(!ui.button("Command").clicked());
                }
                assert!(!render_settings_backdrop(ui.ctx()));
                assert!(!ui.button("File").clicked());
                pending.restore(ui.ctx());
                assert_eq!(
                    settings_escape_closes_window(ui.ctx(), &mut editor),
                    key == Some(egui::Key::Escape)
                );
                egui::Area::new(egui::Id::new("settings_controls"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(egui::pos2(80.0, 80.0))
                    .show(ui.ctx(), |ui| {
                        toggle_switch(ui, &mut hidden, "Hide command bar");
                    });
            });
        }
        assert_eq!(hidden, !initially_hidden);
    }
}

#[test]
fn escape_cancels_capture_before_closing_settings_and_ignores_repeats() {
    let ctx = egui::Context::default();
    let mut editor = ShortcutEditorState::default();
    editor.begin_capture(crate::app::shortcuts::ShortcutAction::GoBack);
    editor.message = Some(crate::app::shortcuts::ShortcutValidationError::Reserved);

    for (pressed, close, capturing) in [
        (true, false, false),
        (true, false, false), // Holding Esc must not close the window.
        (false, false, false),
        (true, true, false), // A second independent press closes it.
    ] {
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                assert_eq!(settings_escape_closes_window(ui.ctx(), &mut editor), close);
                assert_eq!(editor.is_capturing(), capturing);
                assert!(editor.message.is_none());
                assert!(!ui.input(|input| input.key_pressed(egui::Key::Escape)));
            },
        );
    }
}

#[test]
fn escape_without_capture_closes_settings() {
    let ctx = egui::Context::default();
    let mut editor = ShortcutEditorState::default();
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| assert!(settings_escape_closes_window(ui.ctx(), &mut editor)),
    );
}

#[test]
fn escape_dismisses_a_creation_modal_without_closing_settings() {
    let ctx = egui::Context::default();
    let mut editor = ShortcutEditorState::default();
    for frame in 0..3 {
        let events = if frame == 2 {
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        } else {
            Vec::new()
        };
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                assert!(!render_settings_backdrop(ui.ctx()));
                assert!(!settings_escape_closes_window(ui.ctx(), &mut editor));
                let modal = egui::Modal::new(egui::Id::new("test_creation")).show(ui.ctx(), |ui| {
                    ui.label("Create item");
                });
                assert_eq!(modal.should_close(), frame == 2);
            },
        );
    }
}

#[test]
fn escape_dismisses_a_settings_combo_popup_before_closing_the_window() {
    let ctx = egui::Context::default();
    let mut editor = ShortcutEditorState::default();
    let button = std::cell::Cell::new(egui::Pos2::ZERO);
    let mut draw = |ui: &mut egui::Ui, expect_close: bool| {
        assert_eq!(
            settings_escape_closes_window(ui.ctx(), &mut editor),
            expect_close
        );
        let combo = egui::ComboBox::from_id_salt("new_tab_location")
            .selected_text("Folder")
            .show_ui(ui, |ui| {
                ui.label("Folder");
            });
        button.set(combo.response.rect.center());
    };
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| draw(ui, false));
    let point = button.get();
    for pressed in [true, false] {
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| draw(ui, false),
        );
    }
    assert!(egui::Popup::is_any_open(&ctx));
    // Give the newly opened popup its sizing pass.
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| draw(ui, false));
    let escape = |pressed| egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![escape(true)],
            ..Default::default()
        },
        |ui| draw(ui, false),
    );
    assert!(!egui::Popup::is_any_open(&ctx));
    // Holding Escape after closing the popup must not close settings as well.
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![escape(true)],
            ..Default::default()
        },
        |ui| draw(ui, false),
    );
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![escape(false)],
            ..Default::default()
        },
        |ui| draw(ui, false),
    );
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![escape(true)],
            ..Default::default()
        },
        |ui| draw(ui, true),
    );
}
