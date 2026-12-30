use crate::app::column_state::choices::{self, quick_sort::Criterion};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::SortMode;
use crate::domain::list_columns::{ColumnPreferences, ColumnScope};
use crate::infrastructure::windows::column_properties::PropertyColumn;
use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon, ToolButton};
use eframe::egui;
use rust_i18n::t;

mod picker;

pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let scope = choices::scope(app);
    let prefs = &mut app.quick_sort;
    let columns = &mut app.columns;
    let (toggled, edit) = SettingRow::new(&t!("settings.quick_sort"))
        .icon(SettingsIcon::Sort)
        .description(&t!("settings.quick_sort_description"))
        .toggle_with_body(ui, &mut prefs.enabled, |ui, enabled| {
            if !enabled {
                return None;
            }
            egui::CollapsingHeader::new(t!("settings.quick_sort_customize"))
                .id_salt("quick_sort_buttons")
                .show(ui, |ui| {
                    settings_ui::hint(ui, &t!("settings.quick_sort_hint"));
                    let criteria: Vec<_> = choices::quick_sort::criteria(
                        scope,
                        &columns.preferences,
                        &columns.catalog,
                        &prefs.buttons,
                    )
                    .collect();
                    let edited = editor(ui, &criteria, &columns.catalog);
                    let picked = picker::show(
                        ui,
                        &criteria,
                        scope,
                        &columns.catalog,
                        columns.catalog_loaded,
                        columns.catalog_failed,
                    );
                    picked.or(edited)
                })
                .body_returned
                .flatten()
        });
    if !toggled && edit.is_none() {
        return;
    }
    let buttons_changed = edit.is_some_and(|edit| {
        edit.apply(
            scope,
            &mut columns.preferences,
            &columns.catalog,
            &mut prefs.buttons,
        )
    });
    app.quick_sort_dirty |= toggled || buttons_changed;
    app.save_preferences();
    ui.ctx().request_repaint();
}

enum Edit {
    Add(SortMode),
    Remove(SortMode),
    Move(usize, usize),
}

impl Edit {
    /// A Details-only edit must persist the layout without rewriting shared buttons.
    fn apply(
        self,
        scope: ColumnScope,
        columns: &mut ColumnPreferences,
        catalog: &[PropertyColumn],
        buttons: &mut Vec<SortMode>,
    ) -> bool {
        match self {
            Self::Add(mode) => buttons.push(mode),
            Self::Remove(mode) => {
                return choices::quick_sort::remove_criterion(
                    mode, scope, columns, catalog, buttons,
                );
            }
            Self::Move(from, to) => buttons.swap(from, to),
        }
        choices::quick_sort::sync_details(columns, catalog, buttons);
        true
    }
}

fn editor(ui: &mut egui::Ui, criteria: &[Criterion], catalog: &[PropertyColumn]) -> Option<Edit> {
    let mut edit = None;
    for (position, &criterion) in criteria.iter().enumerate() {
        let mode = criterion.mode;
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
                    edit = Some(Edit::Remove(mode));
                }
                let Some(index) = criterion.saved_index else {
                    return;
                };
                // Keep the slots of buttons belonging to other locations.
                let down = criteria.get(position + 1).and_then(|c| c.saved_index);
                let up = position
                    .checked_sub(1)
                    .and_then(|i| criteria[i].saved_index);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ToolButton::text("↓", &t!("settings.quick_sort_down", name = &label))
                        .enabled(down.is_some())
                        .show(ui)
                        .clicked()
                    {
                        edit = down.map(|to| Edit::Move(index, to));
                    }
                    if ToolButton::text("↑", &t!("settings.quick_sort_up", name = &label))
                        .enabled(up.is_some())
                        .show(ui)
                        .clicked()
                    {
                        edit = up.map(|to| Edit::Move(index, to));
                    }
                });
            });
        });
    }
    edit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::column_state::choices::quick_sort::{button_choices, criteria};
    use crate::domain::file_entry::GroupMode;
    use crate::domain::list_columns::{ColumnId, ColumnScope::Files, PropertyId};

    #[test]
    fn long_property_names_leave_room_for_both_arrows() {
        let ctx = settings_ui::context_with_icon_font();
        let id = ColumnId::Property(PropertyId { fmtid: 7, pid: 3 });
        let catalog = [PropertyColumn {
            id,
            canonical_name: "System.Example".into(),
            label: "A long localized property name ".repeat(4),
        }];
        let buttons = [SortMode::Name, SortMode::Column(id), SortMode::Type];
        let rows: Vec<_> =
            criteria(Files, &ColumnPreferences::default(), &catalog, &buttons).collect();
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(240.0);
            let row = ui.scope(|ui| editor(ui, &rows, &catalog));
            assert!(row.inner.is_none());
            assert!(
                row.response.rect.width() <= 241.0,
                "{:?}",
                row.response.rect
            );
        });
    }

    fn click(
        ctx: &egui::Context,
        buttons: &[SortMode],
        columns: &ColumnPreferences,
        catalog: &[PropertyColumn],
        label: &str,
    ) -> Edit {
        let rows: Vec<_> = criteria(Files, columns, catalog, buttons).collect();
        let frame = |events| {
            let mut edit = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(380.0);
                    edit = editor(ui, &rows, catalog).or(edit.take());
                },
            );
            (output, edit)
        };
        let (output, edit) = frame(vec![]);
        assert!(edit.is_none());
        let tree = output.platform_output.accesskit_update.unwrap();
        let drive = choices::sort_label(SortMode::DriveLetter, &[]);
        assert!(!tree.nodes.iter().any(|(_, n)| n.label() == Some(&drive)));
        let mut matches = tree.nodes.iter().filter(|(_, n)| n.label() == Some(label));
        let node = &matches
            .next()
            .unwrap_or_else(|| panic!("missing control: {label}"))
            .1;
        assert!(matches.next().is_none(), "duplicate control: {label}");
        let bounds = node.bounds().unwrap();
        let pos = egui::pos2(
            bounds.x0.midpoint(bounds.x1) as f32,
            bounds.y0.midpoint(bounds.y1) as f32,
        );
        let pointer = |pressed| {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ])
            .1
        };
        assert!(pointer(true).is_none());
        pointer(false).unwrap_or_else(|| panic!("no edit: {label}"))
    }

    #[test]
    fn removing_a_details_criterion_also_hides_it_in_group_by_and_survives_reload() {
        let ctx = settings_ui::context_with_icon_font();
        ctx.enable_accesskit();
        let id = ColumnId::Property(PropertyId { fmtid: 1, pid: 7 });
        let catalog = [PropertyColumn {
            id,
            canonical_name: "System.Media.Duration".into(),
            label: "Length".into(),
        }];
        let mut columns = ColumnPreferences::default();
        columns.files.set_visible(id, true);
        columns.search_results.set_visible(id, true);
        let mut buttons = choices::FILE_SORT_MODES.to_vec();
        let offered = |columns: &ColumnPreferences| {
            choices::group_options(Files, columns, &catalog)
                .iter()
                .any(|(mode, _)| *mode == GroupMode::Column(id))
        };
        assert!(offered(&columns));
        let edit = click(&ctx, &buttons, &columns, &catalog, "Length");
        let buttons_changed = edit.apply(Files, &mut columns, &catalog, &mut buttons);
        assert!(!buttons_changed);
        assert_eq!(buttons, choices::FILE_SORT_MODES);
        let saved = serde_json::to_string(&columns).unwrap();
        let restored = ColumnPreferences::load(Some(&saved));
        assert!(!restored.files.is_visible(id));
        assert!(restored.search_results.is_visible(id));
        assert!(!offered(&restored));
        assert!(!button_choices(Files, &restored, &catalog, &buttons)
            .iter()
            .any(|(mode, _)| *mode == SortMode::Column(id)));
    }

    #[test]
    fn reordering_and_removing_file_criteria_preserves_hidden_drive_buttons() {
        let ctx = settings_ui::context_with_icon_font();
        ctx.enable_accesskit();
        let mut buttons = choices::FILE_SORT_MODES.to_vec();
        buttons.insert(1, SortMode::DriveLetter);
        let mut columns = ColumnPreferences::default();
        let mut click = |label: &str| {
            let edit = click(&ctx, &buttons, &columns, &[], label);
            assert!(edit.apply(Files, &mut columns, &[], &mut buttons));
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
