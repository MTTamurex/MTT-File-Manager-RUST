//! Popup frames share a render target with the file list. Composite just the
//! frame over the window material, keeping labels and previews above it.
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
    pub(crate) fn new(original: Color32, effect: WindowEffects, accent: Color32) -> Self {
        let visibility = if effect.kind.uses_system_backdrop() {
            0.55
        } else {
            0.24
        };
        let fill = paint::tint(original, effect, visibility);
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
        if effect.kind == Effect::Off || effect.intensity == 0 || ctx.will_discard() {
            return;
        }
        let popups = ctx.memory(|memory| {
            let mut layers = memory.areas().visible_layer_ids();
            layers.retain(|layer| match layer.order {
                egui::Order::Tooltip => true,
                egui::Order::Foreground => memory
                    .data
                    .get_temp::<MenuState>(layer.id.with(MenuState::ID))
                    .is_some(),
                _ => false,
            });
            layers
        });
        if popups.is_empty() {
            return;
        }
        let accent = crate::ui::theme::accent_color(ctx);
        ctx.graphics_mut(|graphics| {
            for layer in popups {
                if let Some(list) = graphics.get_mut(layer) {
                    // Frame::begin reserves the first slot before the contents
                    // are laid out. Leave every subsequent paint job untouched.
                    list.mutate_shape(egui::layers::ShapeIdx(0), |entry| {
                        compose_frame(&mut entry.shape, effect, accent);
                    });
                }
            }
        });
    }
}

fn compose_frame(shape: &mut Shape, effect: WindowEffects, accent: Color32) {
    // Frame::paint returns either a rectangle or [shadow, rectangle].
    // Shadows are suppressed where a popup crosses the native video surface.
    let frame = match shape {
        Shape::Vec(parts) => match parts.last_mut() {
            Some(frame) => frame,
            None => return,
        },
        frame => frame,
    };
    let Shape::Rect(rect) = frame else { return };
    if rect.brush.is_some() || !rect.rect.is_positive() || rect.fill.a() == 0 {
        return;
    }
    let original = rect.fill;
    let background = PopupBackground::new(original, effect, accent);
    if background.fill.a() == original.a() {
        return;
    }
    rect.fill = background.fill;

    // Retain the original fade-in: (1 - mask) * (1 - tint) = 1 - original.
    // At full opacity no earlier text or shadow can bleed into the popup.
    let coverage = f32::from(original.a() - rect.fill.a()) / f32::from(255 - rect.fill.a());
    let mask = RectShape::filled(
        rect.rect,
        rect.corner_radius,
        Color32::WHITE.gamma_multiply(coverage),
    )
    .with_texture(
        eframe::egui_wgpu::DESTINATION_OUT,
        egui::Rect::from_pos(egui::epaint::WHITE_UV),
    );
    let mut layers = vec![Shape::Rect(mask), Shape::Rect(rect.clone())];
    if let Some([light, tint]) = background.reflection {
        layers.push(reflection(rect, light, tint));
    }
    *frame = Shape::Vec(layers);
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
