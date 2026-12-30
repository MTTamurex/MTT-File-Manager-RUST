use super::{column_options, group_controls, sort_controls, ITEM_GAP};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::SortMode;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

mod icons;
#[cfg(test)]
mod tests;

const GAP: f32 = 2.0;
const HEIGHT: f32 = 28.0;
const MORE: &str = "…";

struct Button {
    mode: SortMode,
    icon: Option<icons::Icon>,
    label: String,
    width: f32,
}

struct Overflow {
    choices: Vec<(SortMode, String)>,
    width: f32,
    selected: bool,
}

pub(super) struct Bar {
    buttons: Vec<Button>,
    overflow: Option<Overflow>,
    active: SortMode,
    descending: bool,
    pub row_width: f32,
}

fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.to_owned(),
            egui::TextStyle::Button.resolve(ui.style()),
            egui::Color32::WHITE,
        )
        .size()
        .x
        .ceil()
}

fn other_controls_width(ui: &egui::Ui, actions: f32, media: bool, group: &str) -> f32 {
    let spacing = ui.spacing();
    let padding = 2.0 * spacing.button_padding.x;
    let group_width = (text_width(ui, group) + padding + spacing.icon_width + spacing.icon_spacing)
        .max(group_controls::MIN_WIDTH);
    let direction = (text_width(ui, "↑").max(text_width(ui, "↓")) + padding).max(HEIGHT);
    // Lock, four view modes, dual panel and search follow the selectors.
    let icons = actions + 7.0;
    let separators = if media { 6.0 } else { 5.0 };
    let separator_width = ui
        .style()
        .separator_style(&Default::default(), Default::default())
        .spacing;
    let play = if media {
        theme::ICON_SIZE_MD + 2.0 * theme::PADDING_SM + ITEM_GAP
    } else {
        0.0
    };
    // The sort buttons form a single group; the other three controls are
    // folder position, grouping and grouping direction.
    icons * 28.0
        + super::grid_button::ARROW_WIDTH
        + separators * separator_width
        + play
        + sort_controls::FOLDERS_POSITION_MENU_WIDTH
        + group_width
        + direction
        + (icons + separators + 3.0) * ITEM_GAP
}

pub(super) fn prepare(
    ui: &egui::Ui,
    app: &ImageViewerApp,
    actions: f32,
    media: bool,
    group: &str,
) -> Option<Bar> {
    let favorites = app
        .quick_sort
        .buttons_for(app.view_mode, app.current_folder_locked);
    if favorites.is_empty() {
        return None;
    }
    let reserved = other_controls_width(ui, actions, media, group);
    let (active, descending) = app.effective_sort();
    Bar::fit(
        ui,
        column_options::quick_sort::button_choices(
            column_options::scope(app),
            &app.columns.preferences,
            &app.columns.catalog,
            favorites,
        ),
        active,
        descending,
        reserved,
    )
}

impl Bar {
    fn fit(
        ui: &egui::Ui,
        choices: Vec<(SortMode, String)>,
        active: SortMode,
        descending: bool,
        reserved: f32,
    ) -> Option<Self> {
        if choices.is_empty() {
            return None;
        }
        let available = ui.available_width() - reserved;
        let padding = (2.0 * ui.spacing().button_padding.x).max(12.0);
        // Reserve space for the arrow even when the criterion is inactive.
        let arrow_width = text_width(ui, " ↑").max(text_width(ui, " ↓"));
        let mut buttons: Vec<_> = choices
            .into_iter()
            .map(|(mode, label)| {
                let icon = icons::Icon::for_mode(mode);
                let width = if icon.is_some() {
                    icons::WIDTH
                } else {
                    text_width(ui, &label) + arrow_width + padding
                };
                Button {
                    mode,
                    icon,
                    label,
                    width,
                }
            })
            .collect();

        let full = buttons.iter().map(|button| button.width + GAP).sum::<f32>() - GAP;
        let mut row_width = reserved + full;
        let overflow = if full > available {
            let width = (text_width(ui, MORE) + padding).max(HEIGHT);
            let mut left = available - width;
            // Reserve the active button first when possible. Extracting the
            // others preserves the configured order in both places.
            let priority = buttons
                .iter()
                .find(|button| button.mode == active && button.width + GAP <= left)
                .map(|button| button.width + GAP);
            left -= priority.unwrap_or_default();
            let choices: Vec<_> = buttons
                .extract_if(.., |button| {
                    if button.mode == active && priority.is_some() {
                        return false;
                    }
                    let needed = button.width + GAP;
                    if needed > left {
                        return true;
                    }
                    left -= needed;
                    false
                })
                .map(|button| (button.mode, button.label))
                .collect();
            row_width =
                reserved + width + buttons.iter().map(|button| button.width + GAP).sum::<f32>();
            Some(Overflow {
                selected: choices.iter().any(|(mode, _)| *mode == active),
                choices,
                width,
            })
        } else {
            None
        };

        Some(Self {
            buttons,
            overflow,
            active,
            descending,
            row_width,
        })
    }

    pub(super) fn show(self, ui: &mut egui::Ui, locked: bool) -> Option<SortMode> {
        ui.push_id("quick_sort", |ui| {
            if locked {
                ui.disable();
            }
            ui.spacing_mut().item_spacing.x = GAP;
            ui.visuals_mut().selection.bg_fill = theme::selection_color(ui.ctx());
            ui.visuals_mut().selection.stroke.color = theme::selection_text_color(ui.ctx());
            let mut clicked = None;
            for button in self.buttons {
                let selected = self.active == button.mode;
                let response = ui
                    .push_id(button.mode, |ui| match button.icon {
                        Some(icon) => icon.show(ui, selected.then_some(self.descending)),
                        None if selected => {
                            let label = format!("{} {}", button.label, arrow(self.descending));
                            sort_button(ui, label, button.width, true)
                                .on_hover_text(t!("secondary_toolbar.reverse_order"))
                        }
                        None => sort_button(ui, button.label, button.width, false),
                    })
                    .inner;
                if response.clicked() {
                    clicked = Some(button.mode);
                }
            }

            if let Some(menu) = self.overflow {
                clicked = menu
                    .show(ui, self.active, arrow(self.descending))
                    .or(clicked);
            }
            clicked
        })
        .inner
    }
}

fn arrow(descending: bool) -> &'static str {
    if descending {
        "↓"
    } else {
        "↑"
    }
}

impl Overflow {
    fn show(self, ui: &mut egui::Ui, active: SortMode, arrow: &str) -> Option<SortMode> {
        let id = ui.make_persistent_id("more_sort_options");
        let tooltip = t!("secondary_toolbar.more_sort_options");
        let response =
            sort_button(ui, MORE.into(), self.width, self.selected).on_hover_text(tooltip.as_ref());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tooltip.as_ref())
        });
        if !ui.is_enabled() {
            egui::Popup::close_id(ui.ctx(), id);
            return None;
        }
        let mut clicked = None;
        egui::Popup::menu(&response)
            .id(id)
            .style(super::menu_popup_style)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
            .show(|ui| {
                let height = super::criteria_menu_height(ui);
                egui::ScrollArea::vertical()
                    .min_scrolled_height(height)
                    .max_height(height)
                    .show(ui, |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        for (mode, label) in self.choices {
                            let selected = active == mode;
                            let text = if selected {
                                format!("{label} {arrow}")
                            } else {
                                label
                            };
                            if ui.selectable_label(selected, text).clicked() {
                                clicked = Some(mode);
                            }
                        }
                    });
            });
        clicked
    }
}

fn sort_button(ui: &mut egui::Ui, text: String, width: f32, selected: bool) -> egui::Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).text_style(egui::TextStyle::Button))
            .min_size(egui::vec2(width, HEIGHT))
            .selected(selected)
            .corner_radius(4)
            .stroke(egui::Stroke::NONE)
            .wrap_mode(egui::TextWrapMode::Extend),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}
