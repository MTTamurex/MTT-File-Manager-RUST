use crate::app::column_state::choices::additional_columns;
use crate::app::column_state::choices::quick_sort::{candidates, Criterion};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::{SortMode, ViewMode};
use crate::domain::list_columns::{ColumnLayout, ColumnPreferences, ColumnScope};
use crate::infrastructure::windows::column_properties::PropertyColumn;
use eframe::egui;
use rust_i18n::t;
use rustc_hash::FxHashSet;

pub(crate) struct Catalog<'a> {
    pub scope: ColumnScope,
    pub properties: &'a [PropertyColumn],
    pub loaded: bool,
    pub failed: bool,
}

enum Target<'a> {
    QuickSort(&'a [Criterion]),
    Grid(&'a ColumnLayout),
}

pub(crate) fn quick_sort(
    ui: &mut egui::Ui,
    criteria: &[Criterion],
    catalog: Catalog<'_>,
) -> Option<SortMode> {
    let id = ui.make_persistent_id(("quick_sort_picker", catalog.scope));
    let layer = egui::LayerId::new(egui::Order::Foreground, id);
    if ui.button(t!("settings.quick_sort_add")).clicked() {
        ui.data_mut(|data| data.remove::<String>(id));
    } else if ui.memory(|memory| memory.top_modal_layer()) != Some(layer) {
        return None;
    }
    show(ui.ctx(), layer, catalog, Target::QuickSort(criteria))
}

pub(crate) struct GridPicker {
    scope: ColumnScope,
}

impl GridPicker {
    fn layer(scope: ColumnScope) -> egui::LayerId {
        egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new(("grid_sort_picker", scope)),
        )
    }

    /// Open on the next pass, before the file view handles keyboard shortcuts.
    pub(crate) fn request(ctx: &egui::Context, scope: ColumnScope) {
        let layer = Self::layer(scope);
        ctx.memory_mut(|memory| {
            memory.data.remove::<String>(layer.id);
            memory.set_modal_layer(layer);
        });
        ctx.request_repaint();
    }

    pub(crate) fn pending(
        ctx: &egui::Context,
        view: ViewMode,
        locked: bool,
        scope: ColumnScope,
    ) -> Option<Self> {
        let layer = ctx.memory(|memory| memory.top_modal_layer())?;
        (view == ViewMode::Grid && !locked && layer == Self::layer(scope)).then_some(Self { scope })
    }

    pub(crate) fn render(self, app: &mut ImageViewerApp, ctx: &egui::Context) {
        let columns = &mut app.columns;
        if self.pick(
            ctx,
            &mut columns.preferences,
            &columns.catalog,
            columns.catalog_loaded,
            columns.catalog_failed,
        ) {
            app.save_preferences();
        }
    }

    pub(crate) fn pick(
        self,
        ctx: &egui::Context,
        columns: &mut ColumnPreferences,
        properties: &[PropertyColumn],
        loaded: bool,
        failed: bool,
    ) -> bool {
        let catalog = Catalog {
            scope: self.scope,
            properties,
            loaded,
            failed,
        };
        let layout = columns.layout_mut(self.scope);
        let picked = show(ctx, Self::layer(self.scope), catalog, Target::Grid(layout));
        let Some(SortMode::Column(id)) = picked else {
            return false;
        };
        layout.set_visible(id, true);
        true
    }
}

fn show(
    ctx: &egui::Context,
    layer: egui::LayerId,
    catalog: Catalog<'_>,
    target: Target<'_>,
) -> Option<SortMode> {
    let id = layer.id;
    let previous = ctx.data_mut(|data| data.remove_temp::<String>(id));
    let opening = previous.is_none();
    let mut query = previous.unwrap_or_default();

    // Catch outside clicks before they reach the settings window or the grid.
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
    let mut open =
        !outside && !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let grid = matches!(target, Target::Grid(_));
    let picked = super::window(
        ctx,
        id,
        t!("settings.quick_sort_choose").into_owned(),
        opening,
    )
    .order(layer.order)
    .open(&mut open)
    .show(ctx, |ui| {
        let field = super::search(
            ui,
            &mut query,
            &t!("settings.quick_sort_search"),
            catalog.loaded,
            catalog.failed,
        );
        if opening {
            field.request_focus();
        }
        let mut scroll = super::scroll();
        if opening || field.changed() {
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        results(ui, scroll, catalog, target, &query)
    })
    .and_then(|window| window.inner.flatten());
    if open && (!grid || picked.is_none()) {
        ctx.memory_mut(|memory| memory.set_modal_layer(layer));
        ctx.data_mut(|data| data.insert_temp(id, query));
    } else {
        if grid {
            crate::ui::held_keys::reserve_on_dismissal(ctx);
            crate::ui::dialog_input::surrender_focus(ctx, id);
            if ctx.input(|input| input.is_scrolling()) {
                crate::ui::wheel::request_scroll_cancel(ctx);
            }
        }
        ctx.request_repaint();
    }
    picked.filter(|_| open)
}

fn results(
    ui: &mut egui::Ui,
    scroll: egui::ScrollArea,
    catalog: Catalog<'_>,
    target: Target<'_>,
    query: &str,
) -> Option<SortMode> {
    let selected: Vec<_> = match target {
        Target::QuickSort(criteria) => criteria.iter().map(|c| c.mode).collect(),
        Target::Grid(_) => Vec::new(),
    };
    let mut results = candidates(catalog.scope, catalog.properties, &selected, query);
    if let Target::Grid(layout) = target {
        let visible: FxHashSet<_> = additional_columns(layout).map(|column| column.id).collect();
        results
            .retain(|choice| matches!(choice.mode, SortMode::Column(id) if !visible.contains(&id)));
    }
    if results.is_empty() && (catalog.loaded || catalog.failed) {
        scroll.show(ui, |ui| ui.label(t!("search.no_results")));
        return None;
    }
    let height = ui
        .spacing()
        .interact_size
        .y
        .max(ui.spacing().icon_width)
        .max(ui.text_style_height(&egui::TextStyle::Button));
    let mut picked = None;
    scroll.show_rows(ui, height, results.len(), |ui, range| {
        // Keep a single row per criterion so the catalog can skip offscreen rows.
        ui.spacing_mut().interact_size.y = height;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        for result in &results[range] {
            ui.push_id(result.mode, |ui| {
                let response = match target {
                    Target::QuickSort(_) => {
                        let mut checked = selected.contains(&result.mode);
                        ui.checkbox(&mut checked, result.label.as_ref())
                    }
                    Target::Grid(_) => ui.selectable_label(false, result.label.as_ref()),
                };
                if response.clicked() {
                    picked = Some(result.mode);
                }
                if !result.canonical.is_empty() {
                    response.on_hover_text(format!("{}\n{}", result.label, result.canonical));
                }
            });
        }
    });
    picked
}
