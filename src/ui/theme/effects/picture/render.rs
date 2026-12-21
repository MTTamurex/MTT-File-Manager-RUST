use super::{cache, state, Applied, Effect, ImageFit, ImageStatus, Load, Textures};
use crate::ui::theme;
use eframe::egui::{self, pos2, vec2, Color32, ColorImage, Pos2, Rect, Vec2};
use std::sync::Arc;

/// The file supplies the colours; each material sets a minimum softness and
/// mixes them with the current palette before the normal panel tints.
fn material(kind: Effect) -> (f32, f32) {
    match kind {
        Effect::Transparent | Effect::Glass => (0.0, 1.0),
        Effect::Acrylic => (3.5, 0.52),
        Effect::Mica => (5.5, 0.22),
        Effect::MicaAlt => (5.5, 0.36),
        Effect::Off => (0.0, 0.0),
    }
}

/// Destination and normalized source rectangle. Fit leaves theme-coloured
/// margins; Fill crops around the centre without stretching the image.
fn placement(area: Rect, size: Vec2, fit: ImageFit) -> (Rect, Rect) {
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
    let scale = area.size() / size;
    match fit {
        ImageFit::Fill => {
            let visible = scale / scale.max_elem();
            (area, Rect::from_center_size(uv.center(), visible))
        }
        ImageFit::Fit => (
            Rect::from_center_size(area.center(), size * scale.min_elem()),
            uv,
        ),
        ImageFit::Stretch => (area, uv),
    }
}

struct Layers {
    textures: Arc<Textures>,
    fit: ImageFit,
    level: usize,
    fraction: f32,
    base: Color32,
    tint: Color32,
}

impl Layers {
    fn new(ctx: &egui::Context, applied: Applied, base: Color32) -> Option<Self> {
        let effect = applied.effective();
        if !effect.active() {
            return None;
        }
        let ImageStatus::Ready { fit, blur } = applied.image? else {
            return None;
        };
        let Load::Ready(textures) = cache(ctx)?.load else {
            return None;
        };
        let (minimum, opacity) = material(effect.kind);
        let last = (textures.levels.len() - 1) as f32;
        let level = egui::lerp(minimum..=last, f32::from(blur) / 100.);
        Some(Self {
            textures,
            fit,
            level: level.floor() as usize,
            fraction: level.fract(),
            base,
            tint: base.gamma_multiply(1.0 - opacity),
        })
    }

    fn placement(&self, area: Rect) -> (Rect, Rect) {
        placement(area, self.textures.levels[0].texture.size_vec2(), self.fit)
    }
}

pub(super) fn base(ctx: &egui::Context) -> Color32 {
    theme::palette::background(ctx, ctx.global_style().visuals.panel_fill).to_opaque()
}

pub(in crate::ui::theme::effects) fn paint(ui: &egui::Ui, applied: Applied) {
    let area = ui.max_rect();
    if !area.is_positive() {
        return;
    }
    let painter = ui.painter();
    let base = base(ui.ctx());
    painter.rect_filled(area, 0, base);
    let Some(layers) = Layers::new(ui.ctx(), applied, base) else {
        return;
    };
    let (rect, uv) = layers.placement(area);
    let levels = &layers.textures.levels;
    painter.image(levels[layers.level].texture.id(), rect, uv, Color32::WHITE);
    // The GPU blends adjacent blur levels. The slider only changes vertex
    // colours and texture selection; resizing only changes the two rectangles.
    if layers.fraction > 0.0 {
        painter.image(
            levels[layers.level + 1].texture.id(),
            rect,
            uv,
            Color32::WHITE.gamma_multiply(layers.fraction),
        );
    }
    if layers.tint.a() != 0 {
        painter.rect_filled(rect, 0, layers.tint);
    }
}

/// GDI has no access to egui textures. Cache one opaque rendering of their
/// small CPU previews for the lifetime of the tray menu at its current size.
pub(crate) struct TrayImage {
    layers: Layers,
    pixels: ColorImage,
}

pub(crate) fn tray_image(ctx: &egui::Context) -> Option<TrayImage> {
    let applied = state(ctx, egui::ViewportId::ROOT);
    Some(TrayImage {
        layers: Layers::new(ctx, applied, base(ctx))?,
        pixels: ColorImage::filled([0, 0], Color32::TRANSPARENT),
    })
}

impl TrayImage {
    pub(crate) fn pixels(&mut self, width: usize, height: usize) -> &[Color32] {
        if self.pixels.size != [width, height] {
            let layers = &self.layers;
            let area = Rect::from_min_size(Pos2::ZERO, vec2(width as f32, height as f32));
            let (rect, uv) = layers.placement(area);
            let levels = &layers.textures.levels;
            self.pixels = ColorImage::filled([width, height], layers.base);
            for y in 0..height {
                for x in 0..width {
                    let pos = pos2(x as f32 + 0.5, y as f32 + 0.5);
                    if !rect.contains(pos) {
                        continue;
                    }
                    let uv = uv.min + (pos - rect.min) / rect.size() * uv.size();
                    let sample = |i: usize| layers.base.blend(bilinear(&levels[i].preview, uv));
                    let mut color = sample(layers.level);
                    if layers.fraction > 0.0 {
                        color = color.lerp_to_gamma(sample(layers.level + 1), layers.fraction);
                    }
                    self.pixels[(x, y)] = color.blend(layers.tint);
                }
            }
        }
        &self.pixels.pixels
    }
}

fn bilinear(image: &ColorImage, uv: Pos2) -> Color32 {
    let [w, h] = image.size;
    let x = (uv.x * w as f32 - 0.5).clamp(0., (w - 1) as f32);
    let y = (uv.y * h as f32 - 0.5).clamp(0., (h - 1) as f32);
    let left = x as usize;
    let right = (left + 1).min(w - 1);
    let top = y as usize;
    let row = |i| image[(left, i)].lerp_to_gamma(image[(right, i)], x.fract());
    row(top).lerp_to_gamma(row((top + 1).min(h - 1)), y.fract())
}
