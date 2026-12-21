//! In-window popups blend over the file list and thumbnails already painted
//! in the same frame. Only the popup background changes opacity.
use super::{current, paint, Effect, WindowEffects};
use eframe::egui::{self, containers::menu::MenuState, epaint::RectShape, Color32, Shape};

/// Standalone areas (including the shell menu and its submenus) use the same
/// marker that `egui::Popup::show` sets for built-in menus and combo boxes.
pub(crate) fn popup_frame(ui: &egui::Ui) -> egui::Frame {
    MenuState::mark_shown(ui.ctx(), ui.layer_id().id);
    egui::Frame::popup(ui.style())
}

/// Shared by in-window frames and the system tray's native tool window.
pub(crate) struct PopupBackground {
    fill: Color32,
    reflection: Option<[Color32; 2]>,
}

impl PopupBackground {
    pub(crate) fn for_tray(original: Color32, effect: WindowEffects, accent: Color32) -> Self {
        // The tray has its own HWND, where Windows can supply a soft backdrop.
        if effect.kind.uses_system_backdrop() {
            Self {
                fill: paint::tint(original, effect, 0.55),
                reflection: None,
            }
        } else {
            Self::over_content(original, effect, accent)
        }
    }

    fn over_content(original: Color32, effect: WindowEffects, accent: Color32) -> Self {
        // Sharp thumbnails and file names need a denser tint for legible labels.
        let fill = paint::tint(original, effect, 0.24);
        let reflection = (effect.kind == Effect::Glass && effect.intensity > 0).then(|| {
            let strength = f32::from(effect.intensity) / 100.0 * f32::from(original.a()) / 255.0;
            [
                Color32::WHITE.gamma_multiply(0.15 * strength),
                accent.gamma_multiply(0.10 * strength),
            ]
        });
        Self { fill, reflection }
    }

    pub(crate) fn color_at(&self, position: f32) -> Color32 {
        match self.reflection {
            Some([light, tint]) => self.fill.blend(light.lerp_to_gamma(tint, position)),
            None => self.fill,
        }
    }
}

pub(crate) struct PopupEffects;

impl egui::Plugin for PopupEffects {
    fn debug_name(&self) -> &'static str {
        "Popup effects"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        let effect = current(ctx);
        if !effect.active() || ctx.will_discard() {
            return;
        }
        let accent = crate::ui::theme::accent_color(ctx);
        visit_popup_frames(ctx, |frame, _| compose_frame(frame, effect, accent));
    }
}

/// Both the native video cutouts and the tint must follow the frame
/// actually painted in this pass. Area bounds can outlive a closed menu.
pub(crate) fn visit_popup_frames(
    ctx: &egui::Context,
    mut visit: impl FnMut(&mut Shape, Option<&mut RectShape>),
) {
    let popups = ctx.memory(|memory| {
        let mut layers = memory.areas().visible_layer_ids();
        // Tooltip order is also used for drag feedback.
        layers.retain(|layer| {
            matches!(layer.order, egui::Order::Tooltip | egui::Order::Foreground)
                && memory
                    .data
                    .get_temp::<MenuState>(layer.id.with(MenuState::ID))
                    .is_some()
        });
        layers
    });
    if popups.is_empty() {
        return;
    }
    ctx.graphics_mut(|graphics| {
        for layer in popups {
            if let Some(list) = graphics.get_mut(layer) {
                // Frame::begin reserves the first slot. Frame::paint puts
                // either a rectangle or [shadow, rectangle] there.
                list.mutate_shape(egui::layers::ShapeIdx(0), |entry| match &mut entry.shape {
                    Shape::Vec(parts) => {
                        if let [Shape::Rect(shadow), frame] = parts.as_mut_slice() {
                            visit(frame, Some(shadow));
                        }
                    }
                    frame => visit(frame, None),
                });
            }
        }
    });
}

fn compose_frame(frame: &mut Shape, effect: WindowEffects, accent: Color32) {
    let Shape::Rect(rect) = frame else { return };
    if rect.brush.is_some() || !rect.rect.is_positive() || rect.fill.a() == 0 {
        return;
    }
    // Preserve the pixels beneath the frame, including during egui's fade-in.
    let background = PopupBackground::over_content(rect.fill, effect, accent);
    rect.fill = background.fill;
    if let Some([light, tint]) = background.reflection {
        *frame = Shape::Vec(vec![
            Shape::Rect(rect.clone()),
            reflection(rect, light, tint),
        ]);
    }
}

fn reflection(frame: &RectShape, light: Color32, tint: Color32) -> Shape {
    use egui::epaint::tessellator::{path, Path};

    let rect = frame.rect;
    let mut points = Vec::new();
    path::rounded_rectangle(&mut points, rect, frame.corner_radius.into());
    let mut path = Path::default();
    path.add_line_loop(&points);
    let mut mesh = egui::Mesh::default();
    path.fill(0.0, Color32::WHITE, &mut mesh);
    for vertex in &mut mesh.vertices {
        let uv = (vertex.pos - rect.min) / rect.size();
        vertex.color = light.lerp_to_gamma(tint, (uv.x + uv.y) * 0.5);
    }
    Shape::mesh(mesh)
}
