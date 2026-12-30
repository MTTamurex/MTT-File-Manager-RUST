use super::*;
use crate::app::column_state::choices::{quick_sort, FILE_SORT_MODES};
use crate::domain::file_entry::SortMode;
use crate::domain::list_columns::{ColumnId, ColumnPreferences, MediaColumn, PropertyId};
use crate::ui::components::{settings_ui, settings_window};
use egui::accesskit::{Role, Toggled};
use rust_i18n::t;

fn text(output: &egui::FullOutput, expected: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(label) if label.galley.text() == expected => {
            let center = label.pos + label.galley.size() * 0.5;
            shape.clip_rect.contains(center).then_some(center)
        }
        _ => None,
    })
}

struct Picker {
    ctx: egui::Context,
    buttons: Vec<SortMode>,
    columns: ColumnPreferences,
    catalog: Vec<PropertyColumn>,
    changed: bool,
}

impl Picker {
    fn new() -> Self {
        let ctx = settings_ui::context_with_icon_font();
        ctx.enable_accesskit();
        crate::ui::theme::apply_scroll_style(&ctx);
        let mut picker = Self {
            ctx,
            buttons: FILE_SORT_MODES.to_vec(),
            columns: ColumnPreferences::default(),
            catalog: Vec::new(),
            changed: false,
        };
        picker.frame(vec![]);
        picker
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        self.changed = false;
        self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                assert!(!settings_window::render_settings_backdrop(ui.ctx()));
                egui::Window::new("Settings")
                    .order(egui::Order::Foreground)
                    .fixed_rect(egui::Rect::from_min_size(
                        egui::pos2(20.0, 20.0),
                        egui::vec2(760.0, 560.0),
                    ))
                    .show(ui.ctx(), |ui| {
                        assert!(!ui.checkbox(&mut false, "Other setting").changed());
                        let criteria: Vec<_> = quick_sort::criteria(
                            ColumnScope::Files,
                            &self.columns,
                            &self.catalog,
                            &self.buttons,
                        )
                        .collect();
                        if let Some(edit) = show(
                            ui,
                            &criteria,
                            ColumnScope::Files,
                            &self.catalog,
                            true,
                            false,
                        ) {
                            edit.apply(
                                ColumnScope::Files,
                                &mut self.columns,
                                &self.catalog,
                                &mut self.buttons,
                            );
                            self.changed = true;
                        }
                    });
            },
        )
    }

    fn click(&mut self, label: &str) -> bool {
        let output = self.frame(vec![]);
        let tree = output.platform_output.accesskit_update.unwrap();
        let node = &tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing picker control: {label}"))
            .1;
        let bounds = node.bounds().unwrap();
        let pos = egui::pos2(
            bounds.x0.midpoint(bounds.x1) as f32,
            bounds.y0.midpoint(bounds.y1) as f32,
        );
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        self.changed
    }

    fn open(&mut self) {
        assert!(!self.click(&t!("settings.quick_sort_add")));
        let output = self.frame(vec![]);
        assert!(text(&output, &t!("settings.quick_sort_choose")).is_some());
        let layer = self.ctx.memory(|m| m.top_modal_layer()).unwrap();
        let rect = self.ctx.memory(|m| m.area_rect(layer.id)).unwrap();
        assert!(rect.center().distance(self.ctx.viewport_rect().center()) < 2.0);
        assert!((280.0..=441.0).contains(&rect.width()));
    }

    fn check_state(&mut self, label: &str, expected: Toggled) {
        let tree = self.frame(vec![]).platform_output.accesskit_update.unwrap();
        let mut matches = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::CheckBox && n.label() == Some(label));
        assert_eq!(matches.next().unwrap().1.toggled(), Some(expected));
        assert!(matches.next().is_none());
    }
}

#[test]
fn details_criteria_are_checked_once_and_can_be_removed_from_the_picker() {
    let field = MediaColumn::Resolution;
    let id = ColumnId::Media(field);
    for saved in [false, true] {
        let mut picker = Picker::new();
        picker.columns.files.set_visible(id, true);
        if saved {
            picker.buttons.push(SortMode::Column(id));
            quick_sort::sync_details(&mut picker.columns, &[], &picker.buttons);
        }
        picker.open();
        picker.check_state(&field.label(), Toggled::True);
        assert!(picker.click(&field.label()));
        picker.check_state(&field.label(), Toggled::False);
        assert_eq!(picker.buttons, FILE_SORT_MODES);
        assert!(!picker.columns.files.is_visible(id));
    }
}

#[test]
fn checkboxes_edit_several_buttons_without_closing_or_changing_other_scopes() {
    let mut picker = Picker::new();
    picker.buttons.insert(1, SortMode::DriveLetter);
    picker.open();
    let name = t!("secondary_toolbar.sort_name");
    picker.check_state(&name, Toggled::True);
    assert!(picker.click(&name));
    picker.check_state(&name, Toggled::False);
    for field in [MediaColumn::Resolution, MediaColumn::Height] {
        picker.check_state(&field.label(), Toggled::False);
        assert!(picker.click(&field.label()));
        picker.check_state(&field.label(), Toggled::True);
    }
    assert!(picker.click(&name));
    assert_eq!(
        picker.buttons,
        [
            SortMode::DriveLetter,
            SortMode::Date,
            SortMode::Size,
            SortMode::Type,
            SortMode::Column(ColumnId::Media(MediaColumn::Resolution)),
            SortMode::Column(ColumnId::Media(MediaColumn::Height)),
            SortMode::Name,
        ]
    );
    assert!(!picker.click("Close window"));
    assert!(text(&picker.frame(vec![]), &t!("settings.quick_sort_choose")).is_none());
    picker.open();
    picker.check_state(&name, Toggled::True);
    assert!(!picker.click("Other setting"));
    assert!(text(&picker.frame(vec![]), &t!("settings.quick_sort_choose")).is_none());
}

#[test]
fn search_keeps_checked_matches_and_reopens_with_an_empty_query() {
    let mut picker = Picker::new();
    picker.catalog = (10..360)
        .map(|pid| PropertyColumn {
            id: ColumnId::Property(PropertyId { fmtid: 1, pid }),
            canonical_name: format!("System.Example{pid}"),
            label: format!("Property {pid}"),
        })
        .collect();
    let property = ColumnId::Property(PropertyId { fmtid: 1, pid: 7 });
    picker.catalog.push(PropertyColumn {
        id: property,
        canonical_name: "System.Media.Duration".into(),
        label: "Length".into(),
    });
    picker.open();
    assert!(text(&picker.frame(vec![]), "Length").is_none());
    let center = picker.ctx.viewport_rect().center();
    for _ in 0..6 {
        picker.frame(vec![
            egui::Event::PointerMoved(center),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta: egui::vec2(0.0, -3000.0),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    assert!(text(&picker.frame(vec![]), "Length").is_some());
    picker.frame(vec![egui::Event::Text("duration".into())]);
    assert!(text(&picker.frame(vec![]), &t!("secondary_toolbar.sort_name")).is_none());
    assert!(picker.click("Length"));
    assert_eq!(picker.buttons.last(), Some(&SortMode::Column(property)));
    picker.check_state("Length", Toggled::True);
    assert!(picker.click("Length"));
    assert_eq!(picker.buttons, FILE_SORT_MODES);
    picker.check_state("Length", Toggled::False);
    picker.frame(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(text(&picker.frame(vec![]), &t!("settings.quick_sort_choose")).is_none());
    picker.open();
    picker.check_state(&t!("secondary_toolbar.sort_name"), Toggled::True);
    picker.frame(vec![egui::Event::Text("no matching criterion".into())]);
    assert!(text(&picker.frame(vec![]), &t!("search.no_results")).is_some());
}
