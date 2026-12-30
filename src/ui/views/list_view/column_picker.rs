use super::{column_choices, columns, ListViewContext};
use crate::domain::list_columns::{ColumnId, ColumnLayout, ColumnScope};
use crate::ui::components::catalog_picker;
use eframe::egui::{self, Ui};
use rust_i18n::t;

fn checkbox(ui: &mut Ui, ctx: &mut ListViewContext, id: ColumnId, label: &str) {
    let scope = columns::scope(ctx);
    let layout = ctx.columns.preferences.layout_mut(scope);
    let setting = layout.columns.iter().find(|column| column.id == id);
    let linked = setting.is_some_and(|column| column.quick_sort_position.is_some());
    let mut visible = setting.is_some_and(|column| column.is_visible());
    let response = ui.add_enabled(
        id != ColumnId::Name && !linked,
        egui::Checkbox::new(&mut visible, label),
    );
    if linked {
        response.on_disabled_hover_text(t!("column_headers.quick_sort_linked"));
    } else if response.changed() {
        layout.set_visible(id, visible);
    }
}

fn menu_ids(layout: &ColumnLayout, scope: ColumnScope, is_onedrive_folder: bool) -> Vec<ColumnId> {
    let defaults = ColumnLayout::defaults(scope);
    let mut columns: Vec<_> = layout
        .columns
        .iter()
        .filter(|column| column.is_visible() || defaults.is_visible(column.id))
        .filter(|column| column.id != ColumnId::Status || is_onedrive_folder)
        .collect();
    // Sort only the menu, retaining the saved order within each visibility group.
    columns.sort_by_key(|column| !column.is_visible());
    columns.into_iter().map(|column| column.id).collect()
}

pub(super) fn menu(ui: &mut Ui, ctx: &mut ListViewContext, owner: egui::Id) {
    let scope = columns::scope(ctx);
    let ids = menu_ids(
        ctx.columns.preferences.layout(scope),
        scope,
        ctx.is_onedrive_folder,
    );
    let height = (ui.ctx().content_rect().height() * 0.6).min(300.0);
    egui::ScrollArea::vertical()
        .min_scrolled_height(height)
        .max_height(height)
        .show(ui, |ui| {
            for id in ids {
                ui.push_id(id, |ui| checkbox(ui, ctx, id, &columns::label(ctx, id)));
            }
        });
    ui.separator();
    if ui.button(t!("column_headers.more_columns")).clicked() {
        ctx.columns.show_picker = true;
        ctx.columns.picker_owner = Some(owner);
        ui.ctx().data_mut(|data| {
            data.insert_temp(owner.with("column_picker").with("center_on_open"), true)
        });
        ui.close();
    }
}

pub(super) fn dialog(ui: &mut Ui, ctx: &mut ListViewContext) {
    if !ctx.columns.show_picker || ctx.columns.picker_owner != Some(ctx.rename_click_scope) {
        return;
    }
    let mut open = true;
    picker_window(ui.ctx(), ctx.rename_click_scope.with("column_picker"))
        .open(&mut open)
        .show(ui.ctx(), |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            catalog_picker::search(
                ui,
                &mut ctx.columns.picker_search,
                &t!("column_headers.search"),
                ctx.columns.catalog_loaded,
                ctx.columns.catalog_failed,
            );
            let search = ctx.columns.picker_search.to_lowercase();
            let choices = column_choices::choices(
                ctx.columns.preferences.layout(columns::scope(ctx)),
                &ctx.columns.catalog,
                columns::scope(ctx),
                |id| columns::label(ctx, id),
            );
            catalog_picker::scroll().show(ui, |ui| {
                for (id, label, canonical) in choices {
                    if id == ColumnId::Status && !ctx.is_onedrive_folder {
                        continue;
                    }
                    if !search.is_empty()
                        && !label.to_lowercase().contains(&search)
                        && !canonical.to_lowercase().contains(&search)
                    {
                        continue;
                    }
                    ui.push_id(id, |ui| checkbox(ui, ctx, id, &label));
                }
            });
        });
    ctx.columns.show_picker = open;
}

fn picker_window(ctx: &egui::Context, id: egui::Id) -> egui::Window<'static> {
    let opening = ctx
        .data_mut(|data| data.remove_temp::<bool>(id.with("center_on_open")))
        .unwrap_or(false);
    catalog_picker::window(
        ctx,
        id,
        t!("column_headers.choose_columns").into_owned(),
        opening,
    )
}

#[cfg(test)]
#[path = "column_picker_tests.rs"]
mod tests;
