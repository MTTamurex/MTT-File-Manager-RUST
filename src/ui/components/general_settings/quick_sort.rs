use crate::app::column_state::{choices, ColumnState};
use crate::app::quick_sort::QuickSortPreferences;
use crate::domain::file_entry::SortMode;
use crate::domain::list_columns::ColumnScope;
use crate::infrastructure::windows::column_properties::PropertyColumn;
use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon, ToolButton};
use eframe::egui;
use rust_i18n::t;

mod picker;

pub(super) fn render(
    ui: &mut egui::Ui,
    prefs: &mut QuickSortPreferences,
    columns: &ColumnState,
    scope: ColumnScope,
) -> bool {
    let (toggled, edited) = SettingRow::new(&t!("settings.quick_sort"))
        .icon(SettingsIcon::Sort)
        .description(&t!("settings.quick_sort_description"))
        .toggle_with_body(ui, &mut prefs.enabled, |ui, enabled| {
            if !enabled {
                return false;
            }
            egui::CollapsingHeader::new(t!("settings.quick_sort_customize"))
                .id_salt("quick_sort_buttons")
                .show(ui, |ui| {
                    settings_ui::hint(ui, &t!("settings.quick_sort_hint"));
                    let changed = editor(ui, &mut prefs.buttons, scope, &columns.catalog);
                    let picked = picker::show(
                        ui,
                        &mut prefs.buttons,
                        scope,
                        &columns.catalog,
                        columns.catalog_loaded,
                        columns.catalog_failed,
                    );
                    changed || picked
                })
                .body_returned
                .unwrap_or(false)
        });
    toggled || edited
}

enum Edit {
    Remove(usize),
    Move(usize, usize),
}

fn editor(
    ui: &mut egui::Ui,
    buttons: &mut Vec<SortMode>,
    scope: ColumnScope,
    catalog: &[PropertyColumn],
) -> bool {
    let mut edit = None;
    // Move between visible neighbors while retaining the slots of other locations.
    let visible: Vec<_> = buttons
        .iter()
        .enumerate()
        .filter(|(_, mode)| choices::quick_sort::available(**mode, scope, catalog))
        .map(|(index, _)| index)
        .collect();
    for (position, &index) in visible.iter().enumerate() {
        let mode = buttons[index];
        let label = choices::sort_label(mode, catalog);
        ui.push_id(mode, |ui| {
            ui.horizontal(|ui| {
                let mut checked = true;
                let checkbox = ui
                    .scope(|ui| {
                        // Long Windows property names must leave both arrows reachable.
                        let controls =
                            2.0 * (ToolButton::ICON_BUTTON_WIDTH + ui.spacing().item_spacing.x);
                        ui.set_max_width((ui.available_width() - controls).max(0.0));
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        ui.checkbox(&mut checked, &label)
                    })
                    .inner;
                if checkbox.changed() {
                    edit = Some(Edit::Remove(index));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ToolButton::text("↓", &t!("settings.quick_sort_down", name = &label))
                        .enabled(position + 1 < visible.len())
                        .show(ui)
                        .clicked()
                    {
                        edit = Some(Edit::Move(index, visible[position + 1]));
                    }
                    if ToolButton::text("↑", &t!("settings.quick_sort_up", name = &label))
                        .enabled(position > 0)
                        .show(ui)
                        .clicked()
                    {
                        edit = Some(Edit::Move(index, visible[position - 1]));
                    }
                });
            });
        });
    }
    match edit {
        Some(Edit::Remove(index)) => {
            buttons.remove(index);
        }
        Some(Edit::Move(from, to)) => buttons.swap(from, to),
        None => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_property_names_leave_room_for_both_arrows() {
        use crate::domain::list_columns::{ColumnId, PropertyId};
        let ctx = settings_ui::context_with_icon_font();
        let id = ColumnId::Property(PropertyId { fmtid: 7, pid: 3 });
        let catalog = [PropertyColumn {
            id,
            canonical_name: "System.Example".into(),
            label: "A long localized property name ".repeat(4),
        }];
        let mut buttons = vec![SortMode::Name, SortMode::Column(id), SortMode::Type];
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(240.0);
            let row = ui.scope(|ui| editor(ui, &mut buttons, ColumnScope::Files, &catalog));
            assert!(!row.inner);
            assert!(
                row.response.rect.width() <= 241.0,
                "{:?}",
                row.response.rect
            );
        });
    }

    #[test]
    fn reordering_and_removing_file_criteria_preserves_hidden_drive_buttons() {
        let ctx = settings_ui::context_with_icon_font();
        ctx.enable_accesskit();
        let mut buttons = choices::FILE_SORT_MODES.to_vec();
        buttons.insert(1, SortMode::DriveLetter);
        let mut click = |label: &str| {
            let mut frame = |events| {
                let mut changed = false;
                let output = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(380.0);
                        changed |= editor(ui, &mut buttons, ColumnScope::Files, &[]);
                    },
                );
                (output, changed)
            };
            let (output, _) = frame(vec![]);
            let tree = output.platform_output.accesskit_update.unwrap();
            let drive = choices::sort_label(SortMode::DriveLetter, &[]);
            assert!(!tree
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some(&drive)));
            let bounds = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap_or_else(|| panic!("missing control: {label}"))
                .1
                .bounds()
                .unwrap();
            let pos = egui::pos2(
                bounds.x0.midpoint(bounds.x1) as f32,
                bounds.y0.midpoint(bounds.y1) as f32,
            );
            for pressed in [true, false] {
                let (_, changed) = frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
                assert_eq!(changed, !pressed, "{label}");
            }
            buttons.clone()
        };
        let label = |mode| choices::sort_label(mode, &[]);
        let date = label(SortMode::Date);
        let moved = click(&t!("settings.quick_sort_up", name = &date));
        assert_eq!(
            &moved[..3],
            &[SortMode::Date, SortMode::DriveLetter, SortMode::Name]
        );
        let restored = click(&t!("settings.quick_sort_down", name = &date));
        assert_eq!(
            &restored[..3],
            &[SortMode::Name, SortMode::DriveLetter, SortMode::Date]
        );
        for mode in choices::FILE_SORT_MODES {
            click(&label(mode));
        }
        assert_eq!(buttons, [SortMode::DriveLetter]);
    }
}
