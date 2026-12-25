use super::{centered, Action, State, GAP};
use crate::ui::components::settings_ui::{paint_focus_outline, paint_icon, SettingsIcon};
use crate::ui::icon_loader::elevation_shield;
use crate::ui::theme::SettingsColors;
use eframe::egui::{self, vec2, Rect, Sense, Ui, Vec2};
use rust_i18n::t;
use std::sync::Arc;

const ICON: f32 = 18.0;
const PADDING: f32 = 14.0;
const INSET: f32 = PADDING * 2.0 + ICON + GAP;

fn button_height(text: &egui::Galley) -> f32 {
    (text.size().y + 16.0).max(44.0)
}

pub(super) struct Buttons {
    back: Arc<egui::Galley>,
    grant: Arc<egui::Galley>,
    stacked: bool,
    size: Vec2,
}

impl Buttons {
    pub(super) fn new(ui: &Ui, width: f32, colors: SettingsColors) -> Self {
        let available = (width - INSET).max(1.0);
        let back = centered(ui, &t!("toolbar.back"), 14.0, colors.text, available);
        let grant = centered(
            ui,
            &t!("panels.folder_access_grant"),
            14.0,
            colors.warning.lerp_to_gamma(colors.text, 0.25),
            available,
        );
        let combined = back.size().x + grant.size().x + INSET * 2.0 + GAP;
        let stacked = combined > width;
        let size = if stacked {
            vec2(
                (back.size().x.max(grant.size().x) + INSET).min(width),
                button_height(&back) + GAP + button_height(&grant),
            )
        } else {
            vec2(combined, button_height(&back).max(button_height(&grant)))
        };
        Self {
            back,
            grant,
            stacked,
            size,
        }
    }

    pub(super) fn height(&self) -> f32 {
        self.size.y
    }

    pub(super) fn show(
        self,
        ui: &mut Ui,
        state: State<'_>,
        colors: SettingsColors,
    ) -> Option<Action> {
        let (area, _) = ui.allocate_exact_size(self.size, Sense::hover());
        let (back, grant) = if self.stacked {
            let split = area.top() + button_height(&self.back);
            (area.with_max_y(split), area.with_min_y(split + GAP))
        } else {
            let split = area.left() + self.back.size().x + INSET;
            (area.with_max_x(split), area.with_min_x(split + GAP))
        };
        let go_back = button(ui, back, Action::Back, self.back, state.can_go_back, colors);
        let proceed = button(
            ui,
            grant,
            Action::Grant,
            self.grant,
            state.verified && !state.pending,
            colors,
        );
        go_back.or(proceed)
    }
}

fn button(
    ui: &Ui,
    rect: Rect,
    action: Action,
    text: Arc<egui::Galley>,
    enabled: bool,
    colors: SettingsColors,
) -> Option<Action> {
    let enabled = enabled && ui.is_enabled();
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let mut response = ui.interact(rect, ui.id().with(action), sense);
    if enabled {
        response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text.text()));
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if ui.is_rect_visible(rect) {
        let hovered = enabled && response.hovered();
        let pressed = enabled && response.is_pointer_button_down_on();
        let (fill, stroke) = match action {
            Action::Grant => {
                let alpha = if pressed {
                    0.28
                } else if hovered {
                    0.22
                } else {
                    0.14
                };
                (
                    colors.warning.gamma_multiply(alpha),
                    colors.warning.gamma_multiply(0.55),
                )
            }
            Action::Back => {
                let fill = if hovered {
                    colors.control_hover
                } else {
                    colors.control
                };
                (
                    fill,
                    if pressed {
                        colors.accent
                    } else {
                        colors.card_border
                    },
                )
            }
        };
        let mut painter = ui.painter().clone();
        if !enabled {
            painter.multiply_opacity(ui.visuals().disabled_alpha);
        }
        painter.rect(rect, 8.0, fill, (1.0, stroke), egui::StrokeKind::Inside);
        let shield = (action == Action::Grant)
            .then(|| elevation_shield(ui.ctx()))
            .flatten();
        let has_icon = action == Action::Back || shield.is_some();
        let offset = if has_icon { (ICON + GAP) / 2.0 } else { 0.0 };
        let center = rect.center() - vec2(text.size().x / 2.0 + GAP / 2.0, 0.0);
        if let Some(shield) = shield {
            painter.image(
                shield.id(),
                Rect::from_center_size(center, Vec2::splat(ICON)),
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else if action == Action::Back {
            paint_icon(&painter, SettingsIcon::Back, center, ICON, colors.text);
        }
        painter.galley(
            rect.center() + vec2(offset, -text.size().y / 2.0),
            text,
            colors.text,
        );
        if response.has_focus() {
            paint_focus_outline(ui, rect, 8.0);
        }
    }
    (enabled && response.interact_rect.is_positive() && response.clicked()).then_some(action)
}
