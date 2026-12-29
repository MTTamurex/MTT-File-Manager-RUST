use super::*;
use crate::app::shortcuts::ShortcutAction;
use crate::ui::components::{settings_ui::SettingRow, settings_window, shortcut_settings};
use egui::{pos2, vec2, Event, Rect, Shape};

mod scroll;

fn key(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: if key == Key::F {
            Modifiers::CTRL
        } else {
            Modifiers::NONE
        },
    }
}

fn click(pos: egui::Pos2, pressed: bool) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        },
    ]
}

fn text(output: &egui::FullOutput, label: &str) -> Option<Rect> {
    output
        .shapes
        .iter()
        .rev()
        .find_map(|shape| match &shape.shape {
            Shape::Text(text) if text.galley.text() == label => {
                let rect = Rect::from_min_size(text.pos, text.galley.size());
                shape.clip_rect.contains_rect(rect).then_some(rect)
            }
            _ => None,
        })
}

struct Window {
    ctx: egui::Context,
    size: egui::Vec2,
    section: SettingsSection,
    shortcuts: ShortcutBindings,
    editor: ShortcutEditorState,
    closed: bool,
    time: f64,
}

impl Window {
    fn new() -> Self {
        let ctx = settings_ui::context_with_icon_font();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        ctx.enable_accesskit();
        let mut window = Self {
            ctx,
            size: vec2(1000.0, 540.0),
            section: SettingsSection::General,
            shortcuts: ShortcutBindings::default(),
            editor: ShortcutEditorState::default(),
            closed: false,
            time: 0.0,
        };
        window.frame(vec![]);
        window.frame(vec![]);
        window
    }

    fn state(&self) -> Search {
        let id = id(&self.ctx);
        self.ctx.data(|d| d.get_temp(id)).unwrap_or_default()
    }

    fn frame(&mut self, mut events: Vec<Event>) -> egui::FullOutput {
        // Each key in this fixture is a separate keystroke.
        for index in 0..events.len() {
            if let Event::Key { key, modifiers, .. } = events[index] {
                events.push(Event::Key {
                    key,
                    modifiers,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                });
            }
        }
        self.time += 0.04;
        let ctx = self.ctx.clone();
        let mut input = egui::RawInput {
            time: Some(self.time),
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), self.size)),
            events,
            ..Default::default()
        };
        crate::ui::wheel::cancel_pending_scroll(&ctx, &mut input);
        held_keys::filter_raw(&ctx, &mut input, false);
        ctx.run_ui(input, |ui| {
            let pending = settings_window::disable_background(ui);
            let backdrop = settings_window::render_settings_backdrop(&ctx);
            pending.restore(&ctx);
            let mut search = Search::load(&ctx, &self.editor);
            self.closed = keyboard::dismissal_requested(&ctx, &mut self.editor, backdrop);
            settings_window::geometry::window(&ctx, None).show(&ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                settings_window::show_body(ui, !self.closed, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(settings_window::SIDEBAR_WIDTH);
                            if settings_window::render_settings_sidebar(ui, &mut self.section) {
                                search.clear(&ctx);
                            }
                        });
                        ui.vertical(|ui| {
                            if search.show(
                                ui,
                                &mut self.section,
                                &self.shortcuts,
                                &mut self.editor,
                                false,
                            ) {
                                return;
                            }
                            search.page(ui, self.section, |ui| match self.section {
                                SettingsSection::Shortcuts => {
                                    shortcut_settings::render_shortcut_settings_section(
                                        ui,
                                        &mut self.shortcuts,
                                        &mut self.editor,
                                    );
                                }
                                SettingsSection::Appearance => {
                                    ui.add_space(1100.0);
                                    SettingRow::new(&t!("settings.icon_pack"))
                                        .stacked(ui, |ui| ui.add_space(720.0));
                                }
                                _ => {
                                    let mut value = false;
                                    SettingRow::new(&t!("settings.always_on_top"))
                                        .toggle(ui, &mut value);
                                    assert!(!value);
                                }
                            });
                        });
                    });
                });
            });
            search.store(&ctx);
            if self.closed {
                settings_window::finish_input(&ctx);
            }
        })
    }
}

#[test]
fn enter_reveals_an_offscreen_shortcut_without_recording_or_resetting_it() {
    let mut window = Window::new();
    let action = ShortcutAction::ToggleDualPanel;
    let title = t!(action.translation_key());
    let output = window.frame(vec![key(Key::F), Event::Text(title.to_string())]);
    assert_eq!(window.section, SettingsSection::General);
    assert!(text(&output, &title).is_some());
    assert!(text(&output, &t!("settings.always_on_top")).is_none());
    window.frame(vec![key(Key::Enter)]);
    assert_eq!(window.section, SettingsSection::Shortcuts);
    assert!(window.state().query.is_empty());
    window.frame(vec![]);
    let output = window.frame(vec![]);
    assert!(text(&output, &title).is_some());
    assert!(!window.editor.is_capturing());
    assert_eq!(window.shortcuts, ShortcutBindings::default());
    window.time += 3.0;
    let output = window.frame(vec![]);
    assert!(window.state().highlight.is_none());
    assert!(text(&output, &title).is_some());
}

#[test]
fn pointer_selection_reveals_the_start_of_a_tall_row() {
    let mut window = Window::new();
    let title = t!("settings.icon_pack");
    window.frame(vec![key(Key::F), Event::Text(title.to_string())]);
    let output = window.frame(vec![]);
    let pos = text(&output, &title).unwrap().center();
    window.frame(click(pos, true));
    window.frame(click(pos, false));
    assert_eq!(window.section, SettingsSection::Appearance);
    window.frame(vec![]);
    let output = window.frame(vec![]);
    let row = text(&output, &title).expect("the start of the option must remain visible");
    assert!(output
        .shapes
        .iter()
        .any(|s| matches!(&s.shape, Shape::Rect(r)
        if r.rect.contains_rect(row) && r.stroke.width == 2.0)));
}

#[test]
fn arrows_choose_a_result_and_a_new_query_resets_selection() {
    let mut window = Window::new();
    let query = t!("settings.shortcuts");
    window.frame(vec![key(Key::F), Event::Text(query.to_string())]);
    let state = window.state();
    let second = state.results.iter().nth(1).unwrap().destination;
    window.frame(vec![key(Key::ArrowDown)]);
    assert_eq!(window.state().selected, 1);
    window.frame(vec![key(Key::ArrowUp)]);
    assert_eq!(window.state().selected, 0);
    window.frame(vec![key(Key::ArrowDown), key(Key::Enter)]);
    assert_eq!(window.state().highlight.unwrap().destination, second);
    window.frame(vec![]);
    window.frame(vec![key(Key::F), Event::Text(query.to_string())]);
    window.frame(vec![key(Key::ArrowDown)]);
    window.frame(vec![
        key(Key::F),
        Event::Text(t!("settings.language").into_owned()),
    ]);
    let state = window.state();
    assert_eq!(state.selected, 0);
    assert_eq!(
        state.results.iter().next().unwrap().destination.key,
        "settings.language"
    );
}

#[test]
fn no_matches_and_escape_restore_the_page_before_dismissing_settings() {
    let mut window = Window::new();
    let output = window.frame(vec![
        key(Key::F),
        Event::Text("zzzzz-no-match".into()),
        key(Key::Enter),
    ]);
    assert!(text(&output, &t!("search.no_results")).is_some());
    assert_eq!(window.section, SettingsSection::General);
    let output = window.frame(vec![key(Key::Escape)]);
    assert!(!window.closed);
    assert!(window.state().query.is_empty());
    assert!(text(&output, &t!("settings.always_on_top")).is_some());
    window.frame(vec![key(Key::Escape)]);
    assert!(window.closed);
}

#[test]
fn sidebar_and_backdrop_clear_search_even_when_returning_to_the_same_section() {
    let mut window = Window::new();
    let output = window.frame(vec![key(Key::F), Event::Text("GPU".into())]);
    let pos = text(&output, &t!("settings.general")).unwrap().center();
    window.frame(click(pos, true));
    window.frame(click(pos, false));
    assert!(window.state().query.is_empty());
    window.frame(vec![key(Key::F), Event::Text("GPU".into())]);
    assert!(!window.state().query.is_empty());
    window.frame(click(pos2(2.0, 2.0), true));
    window.frame(click(pos2(2.0, 2.0), false));
    assert!(window.closed);
    assert!(window.state().query.is_empty());
}

#[test]
fn composition_keeps_arrows_and_enter_out_of_the_results() {
    let mut window = Window::new();
    let title = t!("settings.graphics").to_string();
    window.frame(vec![
        key(Key::F),
        Event::Ime(egui::ImeEvent::Preedit {
            text: title.clone(),
            active_range_chars: None,
        }),
    ]);
    window.frame(vec![key(Key::ArrowDown)]);
    assert_eq!(window.state().selected, 0);
    window.frame(vec![
        key(Key::Enter),
        Event::Ime(egui::ImeEvent::Commit(title.clone())),
    ]);
    assert_eq!(window.section, SettingsSection::General);
    assert_eq!(window.state().query, title);
}

#[test]
fn shortcut_capture_owns_ctrl_f_and_escape() {
    let mut window = Window::new();
    window.section = SettingsSection::Shortcuts;
    window.editor.begin_capture(ShortcutAction::NewTab);
    window.frame(vec![key(Key::Escape)]);
    assert!(!window.closed);
    assert!(!window.editor.is_capturing());
    window.editor.begin_capture(ShortcutAction::NewTab);
    window.frame(vec![key(Key::F)]);
    assert_eq!(window.shortcuts.label(ShortcutAction::NewTab), "Ctrl+F");
    let field = id(&window.ctx);
    assert!(!window.ctx.memory(|m| m.has_focus(field)));
}

#[test]
fn clear_button_is_accessible_and_returns_focus_to_the_editor() {
    let mut window = Window::new();
    window.frame(vec![key(Key::F), Event::Text("GPU".into())]);
    let output = window.frame(vec![]);
    let tree = output.platform_output.accesskit_update.unwrap();
    let find = |key: &str| {
        let name = t!(key);
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(name.as_ref()))
            .unwrap()
            .0
    };
    let field = id(&window.ctx);
    assert_eq!(find("settings.search_hint"), field.accesskit_id());
    window.frame(vec![Event::AccessKitActionRequest(
        egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: find("search.clear_query"),
            data: None,
        },
    )]);
    assert!(window.state().query.is_empty());
    assert!(window.ctx.memory(|m| m.has_focus(field)));
}
