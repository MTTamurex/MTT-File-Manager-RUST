//! Selection and pointer outlines shared by the file views.
use crate::ui::theme;
use eframe::egui::{self, Color32, Stroke};

pub(crate) const PREFERENCE_KEY: &str = "item_border_colors";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct ItemBorderColors {
    pub selection: Option<[u8; 3]>,
    pub hover: Option<[u8; 3]>,
}

impl ItemBorderColors {
    pub(crate) fn load(value: Option<&str>) -> Self {
        value
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default()
    }

    pub(crate) fn serialize(self) -> String {
        serde_json::to_string(&self).expect("item border colors are JSON serializable")
    }
}

pub(crate) fn remember(ctx: &egui::Context, colors: ItemBorderColors) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(PREFERENCE_KEY), colors));
    ctx.request_repaint();
}

fn current(ctx: &egui::Context) -> ItemBorderColors {
    ctx.data(|data| data.get_temp(egui::Id::new(PREFERENCE_KEY)))
        .unwrap_or_default()
}

pub(crate) fn default_hover(ctx: &egui::Context) -> Color32 {
    theme::accent_color(ctx).gamma_multiply(0.35)
}

pub(crate) fn paint(
    ui: &egui::Ui,
    rect: egui::Rect,
    radius: f32,
    selected: bool,
    hovered: bool,
    focused: bool,
) {
    let ctx = ui.ctx();
    let (width, custom) = if selected {
        (2.0, current(ctx).selection)
    } else if hovered {
        (1.0, current(ctx).hover)
    } else if focused {
        // Keyboard focus alone keeps the theme's subtle outline.
        (1.0, None)
    } else {
        return;
    };
    let color = match custom {
        Some([r, g, b]) => Color32::from_rgb(r, g, b),
        None if selected => theme::accent_color(ctx),
        None => default_hover(ctx),
    };
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(width, color),
        egui::StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::navigation_state::ThemeMode;

    fn outlines(ctx: &egui::Context) -> Vec<Stroke> {
        let output = ctx.run_ui(Default::default(), |ui| {
            for (selected, hovered, focused) in [
                (false, false, false),
                (true, false, false),
                (true, true, true),
                (false, true, false),
                (false, false, true),
            ] {
                let (_, rect) = ui.allocate_space(egui::vec2(100.0, 24.0));
                paint(ui, rect, 4.0, selected, hovered, focused);
            }
        });
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) => Some(rect.stroke),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn selection_wins_over_hover_and_focus_keeps_the_theme() {
        let ctx = egui::Context::default();
        remember(
            &ctx,
            ItemBorderColors {
                selection: Some([20, 200, 90]),
                hover: Some([240, 120, 10]),
            },
        );
        let selection = Stroke::new(2.0, Color32::from_rgb(20, 200, 90));
        let hover = Stroke::new(1.0, Color32::from_rgb(240, 120, 10));
        let focus = Stroke::new(1.0, theme::accent_color(&ctx).gamma_multiply(0.35));
        assert_eq!(outlines(&ctx), [selection, selection, hover, focus]);
    }

    #[test]
    fn unset_colors_follow_theme_changes_independently() {
        let ctx = egui::Context::default();
        for mode in [ThemeMode::Light, ThemeMode::GitHubDark] {
            theme::apply_theme_visuals(&ctx, mode);
            let accent = theme::accent_color(&ctx);
            let selection = Stroke::new(2.0, accent);
            let hover = Stroke::new(1.0, accent.gamma_multiply(0.35));
            remember(&ctx, ItemBorderColors::default());
            assert_eq!(outlines(&ctx), [selection, selection, hover, hover]);

            let colors = ItemBorderColors {
                selection: Some([255, 0, 0]),
                hover: None,
            };
            remember(&ctx, colors);
            let red = Stroke::new(2.0, Color32::RED);
            assert_eq!(outlines(&ctx), [red, red, hover, hover]);
        }
    }
}
