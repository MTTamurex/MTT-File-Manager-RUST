//! Application UI scaling, applied on top of the monitor's native Windows DPI.

use eframe::egui;

pub(crate) const PREFERENCE_KEY: &str = "interface_scale";
pub(crate) const DEFAULT: f32 = 1.0;
pub(crate) const MAX: f32 = 2.0;

pub(crate) fn from_preference(value: Option<&str>) -> f32 {
    value
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(DEFAULT, MAX))
        .unwrap_or(DEFAULT)
}

pub(crate) fn apply(ctx: &egui::Context, scale: f32) {
    // The app owns zoom: Ctrl+wheel changes file views, not interface scale.
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    if (ctx.zoom_factor() - scale).abs() > f32::EPSILON {
        ctx.set_zoom_factor(scale);
    }
}

/// Return the displayed percentage as well as the response. Keep zoom stable
/// during a drag so the slider stays under the pointer until release.
pub(crate) fn slider(ui: &mut egui::Ui, scale: &mut f32) -> (egui::Response, f32) {
    let draft_id = ui.make_persistent_id("interface_scale_percent");
    let mut percent = ui
        .data(|data| data.get_temp::<f32>(draft_id))
        .unwrap_or(*scale * 100.0);
    let response = ui.add(
        egui::Slider::new(&mut percent, DEFAULT * 100.0..=MAX * 100.0)
            .clamping(egui::SliderClamping::Edits)
            .step_by(5.0)
            .show_value(false)
            .trailing_fill(true),
    );
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_label(rust_i18n::t!("settings.interface_scale").as_ref());
    });
    if response.is_pointer_button_down_on() {
        ui.data_mut(|data| data.insert_temp(draft_id, percent));
    } else {
        ui.data_mut(|data| data.remove::<f32>(draft_id));
        if response.changed() || response.drag_stopped() {
            *scale = percent / 100.0;
        }
    }
    (response, percent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interface_at_default_preserves_windows_two_hundred_percent_dpi() {
        let ctx = egui::Context::default();
        apply(&ctx, DEFAULT);
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(2.0);
        let _ = ctx.run_ui(input, |_| {});
        assert_eq!(ctx.zoom_factor(), 1.0);
        assert_eq!(ctx.pixels_per_point(), 2.0);
    }

    #[test]
    fn scale_composes_with_native_dpi_and_can_be_reset() {
        let ctx = egui::Context::default();
        apply(&ctx, 1.5);
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(2.0);
        let _ = ctx.run_ui(input.clone(), |_| {});
        assert_eq!(ctx.pixels_per_point(), 3.0);
        assert!(!ctx.options(|options| options.zoom_with_keyboard));

        apply(&ctx, DEFAULT);
        let _ = ctx.run_ui(input, |_| {});
        assert_eq!(ctx.pixels_per_point(), 2.0);
    }
}
