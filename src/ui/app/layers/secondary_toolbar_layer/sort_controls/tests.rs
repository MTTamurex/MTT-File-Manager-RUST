use super::super::group_controls;
use super::*;
use crate::domain::file_entry::GroupMode;
use crate::domain::list_columns::{ColumnId, MediaColumn, PropertyId};

fn position(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|shape| {
        let egui::Shape::Text(text) = &shape.shape else {
            return None;
        };
        let center = text.pos + text.galley.size() * 0.5;
        (text.galley.text() == label && shape.clip_rect.contains(center)).then_some(center)
    })
}

struct Menus {
    ctx: egui::Context,
    columns: ColumnPreferences,
    buttons: Vec<SortMode>,
    catalog: Vec<PropertyColumn>,
    view: ViewMode,
    sort: SortMode,
    group: GroupMode,
}

impl Menus {
    fn new() -> Self {
        let ctx = egui::Context::default();
        crate::ui::theme::apply_scroll_style(&ctx);
        Self {
            ctx,
            columns: ColumnPreferences::default(),
            buttons: column_options::FILE_SORT_MODES.to_vec(),
            catalog: Vec::new(),
            view: ViewMode::Grid,
            sort: SortMode::Date,
            group: GroupMode::None,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let scope = ColumnScope::Files;
        self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                if let Some(picker) = GridPicker::pending(ui.ctx(), self.view, false, scope) {
                    picker.pick(ui.ctx(), &mut self.columns, &self.catalog, true, false);
                    ui.disable();
                    crate::ui::command_palette::block_background_input(ui.ctx());
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(12.0, 0.0);
                    let sort = dropdown(
                        ui,
                        self.sort,
                        self.view,
                        scope,
                        &self.columns,
                        &self.catalog,
                    );
                    let group = group_controls::dropdown(
                        ui,
                        "Group by".into(),
                        self.group,
                        self.columns.layout(scope),
                        || column_options::group_options(scope, &self.columns, &self.catalog),
                    );
                    match (sort, group) {
                        (Some(Action::Select(mode)), None) => self.sort = mode,
                        (None, Some(Action::Select(mode))) => self.group = mode,
                        (Some(Action::Remove(id)), None) | (None, Some(Action::Remove(id))) => {
                            column_options::quick_sort::remove_criterion(
                                SortMode::Column(id),
                                scope,
                                &mut self.columns,
                                &self.catalog,
                                &mut self.buttons,
                            );
                        }
                        (None, None) => {}
                        _ => panic!("one click must not edit both menus"),
                    }
                });
            },
        )
    }

    fn click(&mut self, label: &str) {
        let pos = position(&self.frame(vec![]), label)
            .unwrap_or_else(|| panic!("missing menu item: {label}"));
        self.click_at(pos);
    }

    fn click_at(&mut self, pos: egui::Pos2) {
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
    }

    fn open_picker(&mut self) {
        self.click(&column_options::sort_label(self.sort, &self.catalog));
        self.click(&t!("settings.quick_sort_add"));
        assert!(!egui::Popup::is_any_open(&self.ctx));
        self.frame(vec![]);
        assert!(position(&self.frame(vec![]), &t!("settings.quick_sort_choose")).is_some());
    }
}

#[test]
fn adding_a_grid_property_updates_details_and_both_menus_without_selecting_it() {
    let mut menus = Menus::new();
    let id = ColumnId::Property(PropertyId { fmtid: 1, pid: 7 });
    menus.catalog.push(PropertyColumn {
        id,
        canonical_name: "System.Media.Duration".into(),
        label: "Length".into(),
    });
    menus.click("Group by");
    assert!(position(&menus.frame(vec![]), "Length").is_none());
    menus.click("Group by");

    menus.open_picker();
    menus.frame(vec![egui::Event::Text("duration".into())]);
    assert!(position(&menus.frame(vec![]), &MediaColumn::Width.label()).is_none());
    menus.click("Length");
    assert!(position(&menus.frame(vec![]), &t!("settings.quick_sort_choose")).is_none());
    assert_eq!(menus.sort, SortMode::Date);
    assert_eq!(menus.group, GroupMode::None);
    assert!(menus.columns.files.is_visible(id));
    assert!(!menus.columns.search_results.is_visible(id));
    assert!(!menus.columns.recycle_bin.is_visible(id));
    assert!(!menus.columns.computer.is_visible(id));

    let saved = serde_json::to_string(&menus.columns).unwrap();
    menus.columns = ColumnPreferences::load(Some(&saved));
    menus.open_picker();
    assert!(position(&menus.frame(vec![]), "Length").is_none());
    menus.frame(vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(!menus.ctx.text_edit_focused());
    menus.click("Group by");
    menus.click("Length");
    assert_eq!(menus.group, GroupMode::Column(id));
    menus.click(&t!("secondary_toolbar.sort_date"));
    menus.click("Length");
    assert_eq!(menus.sort, SortMode::Column(id));
}

#[test]
fn grid_offers_only_missing_columns_and_can_restore_a_hidden_one() {
    let mut menus = Menus::new();
    let hidden = ColumnId::Media(MediaColumn::Height);
    menus.columns.files.set_visible(hidden, false);
    menus.columns.files.set_visible(ColumnId::Tags, true);
    column_options::quick_sort::sync_details(
        &mut menus.columns,
        &[],
        &[SortMode::Column(ColumnId::Media(MediaColumn::Width))],
    );
    menus.open_picker();
    let output = menus.frame(vec![]);
    assert!(position(&output, &t!("secondary_toolbar.sort_name")).is_none());
    assert!(position(&output, &t!("column_headers.app_tags")).is_none());
    assert!(position(&output, &MediaColumn::Width.label()).is_none());
    let count = menus.columns.files.columns.len();
    menus.click(&MediaColumn::Height.label());
    assert!(menus.columns.files.is_visible(hidden));
    assert_eq!(menus.columns.files.columns.len(), count);
}

#[test]
fn only_the_grid_dropdown_offers_the_picker() {
    let mut menus = Menus::new();
    menus.columns.files.set_visible(ColumnId::Tags, true);
    menus.view = ViewMode::List;
    menus.click(&t!("secondary_toolbar.sort_date"));
    let output = menus.frame(vec![]);
    assert!(position(&output, &t!("settings.quick_sort_add")).is_none());
    assert!(position(&output, "×").is_some());
    menus.click(&t!("secondary_toolbar.sort_date"));
    menus.view = ViewMode::Grid;
    menus.open_picker();
    assert!(GridPicker::pending(&menus.ctx, ViewMode::Grid, true, ColumnScope::Files).is_none());
    assert!(
        GridPicker::pending(&menus.ctx, ViewMode::Grid, false, ColumnScope::RecycleBin).is_none()
    );
}

#[test]
fn grid_removes_a_column_without_sorting_by_it_and_can_add_it_back() {
    let mut menus = Menus::new();
    let label = MediaColumn::Resolution.label();
    let id = ColumnId::Media(MediaColumn::Resolution);
    menus.click(&t!("secondary_toolbar.sort_date"));
    assert!(position(&menus.frame(vec![]), "×").is_none());
    menus.click(&t!("secondary_toolbar.sort_date"));
    menus.columns.files.set_visible(id, true);
    menus.columns.search_results.set_visible(id, true);
    menus.click(&t!("secondary_toolbar.sort_date"));
    menus.click("×");
    assert!(!egui::Popup::is_any_open(&menus.ctx));
    assert_eq!(menus.sort, SortMode::Date);
    assert_eq!(menus.buttons, column_options::FILE_SORT_MODES);
    let saved = serde_json::to_string(&menus.columns).unwrap();
    menus.columns = ColumnPreferences::load(Some(&saved));
    assert!(!menus.columns.files.is_visible(id));
    assert!(menus.columns.search_results.is_visible(id));
    for menu in ["Group by", &t!("secondary_toolbar.sort_date")] {
        menus.click(menu);
        assert!(position(&menus.frame(vec![]), &label).is_none());
        menus.click(menu);
    }
    menus.open_picker();
    menus.click(&label);
    assert!(menus.columns.files.is_visible(id));
}

#[test]
fn removing_the_selected_column_also_unpins_its_global_button() {
    for manual in [false, true] {
        let mut menus = Menus::new();
        let id = ColumnId::Media(MediaColumn::Resolution);
        let label = MediaColumn::Resolution.label();
        menus.buttons.insert(1, SortMode::Column(id));
        menus.columns.files.set_visible(id, manual);
        menus.columns.search_results.set_visible(id, true);
        column_options::quick_sort::sync_details(&mut menus.columns, &[], &menus.buttons);
        menus.click(&t!("secondary_toolbar.sort_date"));
        menus.click(&label);
        assert_eq!(menus.sort, SortMode::Column(id));
        menus.click(&label);
        menus.click("×");
        assert_eq!(menus.buttons, column_options::FILE_SORT_MODES);
        assert!(!menus.columns.files.is_visible(id));
        assert!(!menus.columns.recycle_bin.is_visible(id));
        assert!(menus.columns.search_results.is_visible(id));
    }
}

#[test]
fn both_dropdowns_remove_the_details_column_in_every_view() {
    for view in [
        ViewMode::Grid,
        ViewMode::List,
        ViewMode::ColumnList,
        ViewMode::Miller,
    ] {
        let date = t!("secondary_toolbar.sort_date");
        for (menu, other) in [(date.as_ref(), "Group by"), ("Group by", date.as_ref())] {
            let mut menus = Menus::new();
            menus.view = view;
            let id = ColumnId::Media(MediaColumn::Width);
            menus.columns.files.set_visible(id, true);
            menus.click(menu);
            menus.click("×");
            assert!(!menus.columns.files.is_visible(id), "{view:?} {menu}");
            assert_eq!(menus.sort, SortMode::Date);
            assert_eq!(menus.group, GroupMode::None);
            menus.click(other);
            let output = menus.frame(vec![]);
            assert!(position(&output, &MediaColumn::Width.label()).is_none());
            assert!(position(&output, "×").is_none());
        }
    }
}

#[test]
fn remove_buttons_align_at_the_right_edge_and_target_the_correct_row() {
    let mut menus = Menus::new();
    menus.ctx.enable_accesskit();
    menus.ctx.set_pixels_per_point(1.25);
    let label = "Duration of the original media presentation";
    let id = ColumnId::Property(PropertyId { fmtid: 1, pid: 7 });
    menus.catalog.push(PropertyColumn {
        id,
        canonical_name: "System.Media.Duration".into(),
        label: label.into(),
    });
    menus.columns.files.set_visible(ColumnId::Tags, true);
    menus.columns.files.set_visible(id, true);
    menus.click(&t!("secondary_toolbar.sort_date"));
    menus.frame(vec![]);
    let output = menus.frame(vec![]);
    let tree = output.platform_output.accesskit_update.unwrap();
    let bounds = |label: &str| {
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .unwrap_or_else(|| panic!("missing menu control: {label}"))
            .1
            .bounds()
            .unwrap()
    };
    let remove = |name: &str| bounds(&t!("secondary_toolbar.remove_criterion", name = name));
    let tags = remove(&t!("column_headers.app_tags"));
    let duration = remove(label);
    assert!((tags.x1 - duration.x1).abs() < 1.0);
    assert!(bounds(label).x1 <= duration.x0);
    let pos = egui::pos2(
        duration.x0.midpoint(duration.x1) as f32,
        duration.y0.midpoint(duration.y1) as f32,
    );
    menus.click_at(pos);
    assert!(!menus.columns.files.is_visible(id));
    assert!(menus.columns.files.is_visible(ColumnId::Tags));
    assert_eq!(menus.sort, SortMode::Date);
}
