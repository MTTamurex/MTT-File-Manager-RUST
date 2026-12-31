use super::super::criteria_menu::Action;
use super::*;
use crate::domain::grid_preferences::ThumbnailLayout;
use crate::domain::list_columns::ColumnId;
use actions::{Availability, SecAction};
use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2, RawInput};
use items::ViewChange;

struct Fixture {
    ctx: egui::Context,
    icons: SvgIconManager,
    action: SecAction,
    change: Option<ViewChange>,
    criterion: Option<Action<ColumnId>>,
    shift: bool,
    locked: bool,
    computer: bool,
    recycle_bin: bool,
    page: Option<Page>,
    size: egui::Vec2,
}

impl Fixture {
    fn new() -> Self {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        theme::apply_scroll_style(&ctx);
        Self {
            ctx,
            icons: Default::default(),
            action: SecAction::None,
            change: None,
            criterion: None,
            shift: false,
            locked: false,
            computer: false,
            recycle_bin: false,
            page: None,
            size: vec2(680., 500.),
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            modifiers: Modifiers {
                shift: self.shift,
                ..Default::default()
            },
            ..Default::default()
        };
        self.page = None;
        self.ctx.clone().run_ui(input, |ui| {
            if owns_input(ui.ctx()) {
                ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            }
            let rect = Rect::from_min_size(pos2(self.size.x - 165., 7.), vec2(165., 32.));
            let mut buttons = layout::row(ui, "menus", rect);
            buttons.spacing_mut().item_spacing.x = 2.;
            for page in Page::MAIN.into_iter().chain([Page::More]) {
                let button = trigger(
                    &mut buttons,
                    &mut self.icons,
                    page,
                    ViewMode::Grid,
                    38.,
                    None,
                );
                popup::show(&button, page, |menu| {
                    self.page = Some(menu.page);
                    match menu.page {
                        Page::More => {
                            for page in Page::MAIN {
                                menu.branch(page, egui::Button::new(page.label()), "", true);
                            }
                        }
                        Page::Actions => {
                            let can = Availability {
                                create_folder: true,
                                cut: true,
                                copy: true,
                                rename: true,
                                paste: !self.locked,
                                delete: true,
                                export: true,
                                empty_recycle_bin: self.recycle_bin.then_some(true),
                            };
                            let action = items::actions(
                                menu,
                                &mut self.icons,
                                &Default::default(),
                                can,
                                true,
                            );
                            if action != SecAction::None {
                                assert_eq!(self.action, SecAction::None);
                                self.action = action;
                            }
                        }
                        Page::Sort => {
                            let title = "Long property title ".repeat(12);
                            let criteria = vec![
                                (ColumnId::Tags, title),
                                (ColumnId::Location, "Location".into()),
                            ];
                            if let Some(action) = menu.criteria(ColumnId::Tags, criteria, Some) {
                                self.criterion = Some(action);
                            }
                        }
                        Page::View | Page::Grid => {
                            if let Some(change) = items::view(
                                menu,
                                &mut self.icons,
                                ViewMode::ColumnList,
                                ThumbnailLayout::Square,
                                self.computer,
                                self.locked,
                            ) {
                                self.change = Some(change);
                            }
                        }
                        _ => {}
                    }
                });
            }
        })
    }

    fn click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.frame(vec![]);
    }

    fn toggle(&mut self, index: usize) {
        self.click(pos2(self.size.x - 146. + 40. * index as f32, 23.));
    }

    fn select(&mut self, label: &str) {
        let pos = self
            .frame(vec![])
            .shapes
            .into_iter()
            .find_map(|s| {
                let egui::Shape::Text(text) = s.shape else {
                    return None;
                };
                let center = text.pos + text.galley.size() * 0.5;
                (text.galley.text() == label && s.clip_rect.contains(center)).then_some(center)
            })
            .unwrap_or_else(|| panic!("missing row: {label}"));
        self.click(pos);
    }

    fn key(&mut self, key: Key) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
            assert!(!self.ctx.input(|input| input.key_pressed(key)));
        }
    }
}

#[test]
fn menu_dismissal_switching_and_disabled_items_do_not_issue_commands() {
    let mut f = Fixture::new();
    f.locked = true;
    f.toggle(0);
    f.select(&t!("context_menu.paste"));
    assert_eq!(f.page, Some(Page::Actions));
    f.toggle(2);
    assert_eq!(f.page, Some(Page::View));
    f.select(&t!("secondary_toolbar.grid"));
    f.select(&Page::Grid.label());
    assert_eq!(f.page, Some(Page::View));
    f.key(Key::Escape);
    assert!(!owns_input(&f.ctx));
    f.toggle(0);
    f.toggle(0);
    assert!(!owns_input(&f.ctx));
    f.toggle(2);
    f.click(pos2(5., 80.));
    assert!(!owns_input(&f.ctx));
    assert_eq!(f.action, SecAction::None);
    assert_eq!(f.change, None);
}

#[test]
fn action_rows_only_return_the_selected_command_and_respect_shift() {
    for (label, expected) in [
        (t!("context_menu.create_folder"), SecAction::CreateFolder),
        (t!("context_menu.cut"), SecAction::Cut),
        (t!("context_menu.copy"), SecAction::Copy),
        (t!("context_menu.paste"), SecAction::Paste),
        (t!("context_menu.rename"), SecAction::Rename),
        (t!("export_listing.title"), SecAction::ExportListing),
        (
            t!("secondary_toolbar.open_selected_media_window"),
            SecAction::PlayMedia,
        ),
        (
            t!("context_menu.delete"),
            SecAction::Delete { permanently: false },
        ),
        (
            t!("context_menu.delete_permanent"),
            SecAction::Delete { permanently: true },
        ),
        (
            t!("secondary_toolbar.empty_recycle_bin"),
            SecAction::EmptyRecycleBin,
        ),
    ] {
        let mut f = Fixture::new();
        f.recycle_bin = expected == SecAction::EmptyRecycleBin;
        f.toggle(0);
        assert_eq!(f.action, SecAction::None);
        f.shift = matches!(expected, SecAction::Delete { permanently: true });
        f.select(&label);
        assert_eq!(f.action, expected);
        assert!(!owns_input(&f.ctx));
    }
}

#[test]
fn recycle_bin_deletion_is_explicitly_permanent_even_without_shift() {
    let mut f = Fixture::new();
    f.recycle_bin = true;
    f.toggle(0);
    f.select(&t!("context_menu.delete_permanent"));
    assert_eq!(f.action, SecAction::Delete { permanently: true });
}

#[test]
fn view_and_grid_options_follow_current_context() {
    for (mode, label) in [
        (ViewMode::List, t!("secondary_toolbar.details")),
        (ViewMode::ColumnList, t!("secondary_toolbar.column_list")),
        (ViewMode::Grid, t!("secondary_toolbar.grid")),
        (ViewMode::Miller, t!("secondary_toolbar.miller_columns")),
    ] {
        let mut f = Fixture::new();
        f.computer = true;
        f.toggle(2);
        f.select(&Page::Grid.label());
        assert_eq!(f.page, Some(Page::View));
        f.select(&label);
        assert_eq!(f.change, Some(ViewChange::Mode(mode)));
    }
}

#[test]
fn keyboard_traverses_overflow_and_grid_options_without_reaching_the_file_view() {
    let mut f = Fixture::new();
    f.size = vec2(400., 260.);
    f.toggle(3);
    f.key(Key::End);
    f.key(Key::ArrowRight);
    assert_eq!(f.page, Some(Page::View));
    f.key(Key::End);
    f.key(Key::Enter);
    assert_eq!(f.page, Some(Page::Grid));
    f.key(Key::ArrowLeft);
    assert_eq!(f.page, Some(Page::View));
    f.key(Key::Home);
    f.key(Key::Tab);
    f.key(Key::ArrowDown);
    f.key(Key::ArrowUp);
    f.key(Key::Space);
    assert_eq!(f.change, Some(ViewChange::Mode(ViewMode::List)));
    assert!(!owns_input(&f.ctx));
}

#[test]
fn reopening_the_menu_after_a_grid_choice_starts_at_the_parent() {
    let mut f = Fixture::new();
    for (layout, label) in crate::ui::components::appearance_settings::grid_layout_choices() {
        f.toggle(2);
        assert_eq!(f.page, Some(Page::View));
        f.select(&Page::Grid.label());
        f.select(&label);
        assert_eq!(f.change, Some(ViewChange::Grid(layout)));
        assert!(!owns_input(&f.ctx));
    }
}

#[test]
fn a_short_overflow_menu_does_not_cap_the_height_of_its_actions_page() {
    let mut f = Fixture::new();
    f.toggle(3);
    f.select(&Page::Actions.label());
    f.select(&t!("context_menu.delete"));
    assert_eq!(f.action, SecAction::Delete { permanently: false });
    assert!(!owns_input(&f.ctx));
}

#[test]
fn truncated_column_labels_leave_a_separate_removal_target() {
    let mut f = Fixture::new();
    f.size = vec2(400., 260.);
    f.toggle(1);
    f.select("×");
    assert_eq!(f.criterion, Some(Action::Remove(ColumnId::Tags)));
    f.toggle(1);
    f.select(&"Long property title ".repeat(12));
    assert_eq!(f.criterion, Some(Action::Select(ColumnId::Tags)));
    f.toggle(1);
    f.key(Key::End);
    f.key(Key::Enter);
    assert_eq!(f.criterion, Some(Action::Remove(ColumnId::Location)));
}

#[test]
fn keyboard_opens_on_the_first_enabled_item_and_escape_returns_to_the_button() {
    for key in [Key::Space, Key::Enter, Key::ArrowDown] {
        let mut f = Fixture::new();
        f.frame(vec![]);
        let id = Page::Actions.button_id();
        f.ctx.memory_mut(|m| m.request_focus(id));
        f.key(key);
        assert_eq!(f.page, Some(Page::Actions));
        f.key(Key::Enter);
        assert_eq!(f.action, SecAction::CreateFolder);
        f.toggle(2);
        f.key(Key::Escape);
        assert!(!owns_input(&f.ctx));
        assert!(f.ctx.memory(|m| m.has_focus(Page::View.button_id())));
    }
}

#[test]
fn keyboard_opens_the_focused_menu_and_can_reach_the_last_scrolled_row() {
    let mut f = Fixture::new();
    f.recycle_bin = true;
    f.size = vec2(400., 260.);
    f.frame(vec![]);
    f.ctx
        .memory_mut(|m| m.request_focus(Page::Actions.button_id()));
    f.key(Key::ArrowDown);
    assert_eq!(f.page, Some(Page::Actions));
    f.key(Key::End);
    for _ in 0..24 {
        f.frame(vec![]);
    }
    let focused = f.ctx.memory(|m| m.focused()).unwrap();
    let row = f.ctx.read_response(focused).unwrap();
    assert!(row.rect.bottom() <= f.size.y);
    f.key(Key::Enter);
    assert_eq!(f.action, SecAction::EmptyRecycleBin);
}
