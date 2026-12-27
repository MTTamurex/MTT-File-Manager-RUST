use eframe::egui;

/// Minimum width of the label column shared by every color setting, so the
/// color buttons of all appearance sections line up.
const MIN_LABEL_WIDTH: f32 = 150.0;
const LABEL_GAP: f32 = 12.0;

/// Widest color label seen in the previous and in the current pass. Translated
/// labels can exceed the minimum, so the column grows to fit the widest one.
#[derive(Clone, Copy, Default)]
struct LabelColumn {
    pass: u64,
    previous_max: f32,
    current_max: f32,
}

/// Label padded to the shared column, then a color button. Call it inside a
/// horizontal layout; returns whether the color changed.
pub(super) fn label_and_color_button(ui: &mut egui::Ui, label: &str, rgb: &mut [u8; 3]) -> bool {
    let rect = ui.label(label).rect;
    crate::ui::components::settings_ui::reveal::mark(ui, label, rect.expand(3.0));
    let label_width = rect.width();
    let column_width = update_column(ui.ctx(), label_width + LABEL_GAP);
    ui.add_space((column_width - label_width).max(0.0));
    ui.color_edit_button_srgb(rgb).changed()
}

fn update_column(ctx: &egui::Context, width: f32) -> f32 {
    let id = egui::Id::new("appearance_color_label_column");
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        let column = data.get_temp_mut_or_default::<LabelColumn>(id);
        if column.pass != pass {
            column.previous_max = column.current_max;
            column.current_max = 0.0;
            column.pass = pass;
        }
        column.current_max = column.current_max.max(width);
        MIN_LABEL_WIDTH
            .max(column.previous_max)
            .max(column.current_max)
    })
}
