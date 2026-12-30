use crate::app::column_state::choices::quick_sort::candidates;
use crate::domain::file_entry::SortMode;
use crate::domain::list_columns::ColumnScope;
use crate::infrastructure::windows::column_properties::PropertyColumn;
use crate::ui::components::catalog_picker;
use eframe::egui;
use rust_i18n::t;

pub(super) fn show(
    ui: &mut egui::Ui,
    buttons: &mut Vec<SortMode>,
    scope: ColumnScope,
    catalog: &[PropertyColumn],
    loaded: bool,
    failed: bool,
) -> bool {
    let id = ui.make_persistent_id(("quick_sort_picker", scope));
    let layer = egui::LayerId::new(egui::Order::Foreground, id);
    let opening = ui.button(t!("settings.quick_sort_add")).clicked();
    let ctx = ui.ctx();
    // Only resume the dialog if it was open on the preceding settings pass.
    if !opening && ctx.memory(|memory| memory.top_modal_layer()) != Some(layer) {
        return false;
    }
    let mut query = ctx
        .data_mut(|data| data.remove_temp::<String>(id))
        .unwrap_or_default();
    if opening {
        query.clear();
    }

    // Settings is itself a foreground window. Catch outside clicks before
    // they can activate a setting or dismiss the entire settings window.
    let screen = ctx.viewport_rect();
    let backdrop = egui::Area::new(id.with("backdrop"))
        .order(layer.order)
        .fixed_pos(screen.min)
        .sense(egui::Sense::CLICK | egui::Sense::DRAG);
    ctx.set_sublayer(backdrop.layer(), layer);
    let outside = backdrop
        .show(ctx, |ui| ui.set_min_size(screen.size()))
        .response
        .clicked();
    if outside || ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        ctx.request_repaint();
        return false;
    }

    let mut open = true;
    let mut changed = false;
    catalog_picker::window(
        ctx,
        id,
        t!("settings.quick_sort_choose").into_owned(),
        opening,
    )
    .order(layer.order)
    .open(&mut open)
    .show(ctx, |ui| {
        let field = catalog_picker::search(
            ui,
            &mut query,
            &t!("settings.quick_sort_search"),
            loaded,
            failed,
        );
        if opening {
            field.request_focus();
        }
        let mut scroll = catalog_picker::scroll();
        if opening || field.changed() {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        let results = candidates(scope, catalog, buttons, &query);
        if results.is_empty() && (loaded || failed) {
            scroll.show(ui, |ui| ui.label(t!("search.no_results")));
            return;
        }
        let height = ui
            .spacing()
            .interact_size
            .y
            .max(ui.spacing().icon_width)
            .max(ui.text_style_height(&egui::TextStyle::Button));
        scroll.show_rows(ui, height, results.len(), |ui, range| {
            // Keep a single row per criterion so the catalog can skip offscreen rows.
            ui.spacing_mut().interact_size.y = height;
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            for result in &results[range] {
                ui.push_id(result.mode, |ui| {
                    let mut checked = buttons.contains(&result.mode);
                    let response = ui.checkbox(&mut checked, result.label.as_ref());
                    if response.changed() {
                        if checked {
                            buttons.push(result.mode);
                        } else {
                            buttons.retain(|mode| *mode != result.mode);
                        }
                        changed = true;
                    }
                    if !result.canonical.is_empty() {
                        response.on_hover_text(format!("{}\n{}", result.label, result.canonical));
                    }
                });
            }
        });
    });
    if open {
        ctx.memory_mut(|memory| memory.set_modal_layer(layer));
        ctx.data_mut(|data| data.insert_temp(id, query));
    } else {
        ctx.request_repaint();
    }
    changed
}

#[cfg(test)]
mod tests;
