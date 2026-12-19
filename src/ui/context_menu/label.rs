use super::{egui, ContextMenuItem, ITEM_ICON_SIZE, ITEM_TEXT_FONT_SIZE};
use crate::ui::icon_loader::elevation_shield;

pub(super) const SHIELD_GAP: f32 = 6.0;

/// Measure and paint the same label, including the fallback if Windows has no shield.
pub(super) fn text_and_shield(
    ctx: &egui::Context,
    item: &ContextMenuItem,
) -> (String, Option<egui::TextureHandle>) {
    let (text, shield) = match &item.elevation_label {
        Some(full_label) => match elevation_shield(ctx) {
            Some(shield) => (&item.text, Some(shield)),
            None => (full_label, None),
        },
        None => (&item.text, None),
    };
    let text = if text.chars().count() > 45 {
        format!("{}…", text.chars().take(43).collect::<String>())
    } else {
        text.clone()
    };
    (text, shield)
}

pub(super) fn paint(
    ui: &egui::Ui,
    item: &ContextMenuItem,
    response: &egui::Response,
    pos: egui::Pos2,
    color: egui::Color32,
) {
    if let Some(full_label) = &item.elevation_label {
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, item.is_enabled, full_label)
        });
    }
    let (text, shield) = text_and_shield(ui.ctx(), item);
    let bounds = ui.painter().text(
        pos,
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(ITEM_TEXT_FONT_SIZE),
        color,
    );
    if let Some(shield) = shield {
        let rect = egui::Rect::from_min_size(
            egui::pos2(bounds.right() + SHIELD_GAP, pos.y - ITEM_ICON_SIZE / 2.0),
            egui::Vec2::splat(ITEM_ICON_SIZE),
        );
        let alpha = if item.is_enabled { 255 } else { 128 };
        egui::Image::new(&shield)
            .tint(egui::Color32::from_white_alpha(alpha))
            .paint_at(ui, rect);
    }
}

#[test]
fn elevated_labels_fit_the_native_shield_after_the_text_in_every_language() {
    use super::{render_single_item, sizing::items_width, SvgIconManager};
    use rust_i18n::t;

    let ctx = egui::Context::default();
    let shield = elevation_shield(&ctx).expect("Windows elevation shield");
    let mut icons = SvgIconManager::new();
    for locale in ["pt-BR", "en", "zh-CN", "ru", "el"] {
        for key in ["context_menu.open_terminal", "context_menu.open_cmd"] {
            let plain = ContextMenuItem::new(1, t!(key, locale = locale));
            let full_key = format!("{key}_admin");
            let full = t!(&full_key, locale = locale);
            let elevated = ContextMenuItem::new(2, &plain.text).with_elevation_label(full);
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let width = items_width(&ctx, &[&elevated]);
                let extra = width - items_width(&ctx, &[&plain]);
                assert!((extra - SHIELD_GAP - ITEM_ICON_SIZE).abs() < 0.1);
                ui.set_width(width);
                render_single_item(ui, &elevated, &mut None, 0, &mut None, &mut icons);
            });
            let text_right = output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == plain.text => {
                    Some(text.pos.x + text.galley.size().x)
                }
                _ => None,
            });
            let icon = output
                .shapes
                .iter()
                .find(|shape| shape.shape.texture_id() == shield.id())
                .expect("native shield")
                .shape
                .visual_bounding_rect();
            assert!(
                icon.left() > text_right.expect("plain label"),
                "{locale}: {key}"
            );
        }
    }
}
