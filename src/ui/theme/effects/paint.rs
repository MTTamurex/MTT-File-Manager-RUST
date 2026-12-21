//! Tint only the background. egui paints glyphs, images and controls at their
//! original opacity. File names get a denser backing than navigation bars.
use super::{current, Effect, WindowEffects};
use eframe::egui::{self, Color32};

pub(super) fn tint(color: Color32, effect: WindowEffects, max_visibility: f32) -> Color32 {
    if !effect.active() {
        return color;
    }
    color.gamma_multiply(1.0 - max_visibility * f32::from(effect.intensity) / 100.0)
}

pub(crate) fn bar(ctx: &egui::Context, color: Color32) -> Color32 {
    let effect = current(ctx);
    let visibility = if effect.kind.uses_system_backdrop() {
        0.86
    } else {
        0.42
    };
    tint(color, effect, visibility)
}

pub(crate) fn surface(ctx: &egui::Context, legacy: Color32) -> Color32 {
    bar(ctx, crate::ui::theme::palette::surface(ctx, legacy))
}

pub(crate) fn navigation_bar(ui: &egui::Ui) -> Color32 {
    let gray = if ui.visuals().dark_mode { 45 } else { 243 };
    surface(ui.ctx(), Color32::from_gray(gray))
}

pub(crate) fn tab_strip(ui: &egui::Ui) -> Color32 {
    if current(ui.ctx()).kind != Effect::Off {
        return navigation_bar(ui);
    }
    let gray = if ui.visuals().dark_mode { 30 } else { 230 };
    crate::ui::theme::palette::tab_strip(ui.ctx(), Color32::from_gray(gray))
}

/// Avoid painting an opaque undercoat beneath a second, tinted surface.
pub(crate) fn base(ctx: &egui::Context, color: Color32) -> Color32 {
    if current(ctx).kind == Effect::Off {
        color
    } else {
        Color32::TRANSPARENT
    }
}

pub(crate) fn content(ctx: &egui::Context, color: Color32) -> Color32 {
    let effect = current(ctx);
    let visibility = if effect.kind.uses_system_backdrop() {
        0.62
    } else {
        0.25
    };
    tint(color, effect, visibility)
}

/// Internal dialogs sit on top of other text in the same framebuffer.
pub(crate) fn overlay(ctx: &egui::Context, color: Color32) -> Color32 {
    tint(color, current(ctx), 0.10)
}

pub(crate) fn window_frame(ctx: &egui::Context) -> egui::Frame {
    let frame = egui::Frame::window(&ctx.global_style());
    frame.fill(overlay(ctx, frame.fill))
}

pub(crate) fn modal(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    let frame = egui::Frame::popup(&ctx.global_style());
    egui::Modal::new(id).frame(frame.fill(overlay(ctx, frame.fill)))
}

pub(crate) fn paint_backdrop(ui: &egui::Ui) {
    let applied = super::state(ui.ctx(), ui.ctx().viewport_id());
    let effect = applied.effective();
    // Loading, missing and disabled images still need an opaque base on a
    // transparent surface, including the first frame after a source change.
    if applied.image.is_some() && applied.requested.active() {
        super::picture::paint(ui, applied);
    }
    paint_glass(ui, effect);
}

/// A soft diagonal highlight and a tinted rim, drawn behind the panels.
/// The mesh is static and needs neither a desktop capture nor an animation.
fn paint_glass(ui: &egui::Ui, effect: WindowEffects) {
    if effect.kind != Effect::Glass {
        return;
    }
    let strength = f32::from(effect.intensity) / 100.0;
    let rect = ui.max_rect();
    let accent = crate::ui::theme::accent_color(ui.ctx());
    let shine = Color32::WHITE.gamma_multiply(0.65 * strength);
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), shine);
    mesh.colored_vertex(rect.right_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.left_bottom(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.right_bottom(), accent.gamma_multiply(0.50 * strength));
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    ui.painter().add(mesh);
    ui.painter().rect_stroke(
        rect,
        0,
        egui::Stroke::new(1.5, Color32::WHITE.gamma_multiply(strength)),
        egui::StrokeKind::Inside,
    );
}
