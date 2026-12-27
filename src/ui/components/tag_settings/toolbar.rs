use super::model::Tab;
use crate::ui::components::settings_ui::reveal;
use eframe::egui;
use rust_i18n::t;

pub(super) struct Actions {
    pub add: bool,
    pub tab: Option<Tab>,
}

pub(super) fn show(ui: &mut egui::Ui, current: Tab) -> Actions {
    let mut actions = Actions {
        tab: match reveal::jump_key(ui) {
            Some("tags.section") => Some(Tab::Tags),
            Some("tags.auto_section") => Some(Tab::AutoTag),
            _ => None,
        },
        add: false,
    };
    let current = actions.tab.unwrap_or(current);
    let labels = [
        if current == Tab::Tags {
            t!("tags.add")
        } else {
            t!("tags.auto_add")
        },
        t!("tags.section"),
        t!("tags.auto_section"),
    ];
    buttons(
        ui,
        [&labels[0], &labels[1], &labels[2]],
        current,
        |index| match index {
            0 => actions.add = true,
            1 => actions.tab = Some(Tab::Tags),
            _ => actions.tab = Some(Tab::AutoTag),
        },
    );
    actions
}

fn buttons(
    ui: &mut egui::Ui,
    labels: [&str; 3],
    current: Tab,
    mut clicked: impl FnMut(usize),
) -> [egui::Rect; 3] {
    let mut rects = [egui::Rect::NOTHING; 3];
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text_width = labels
        .iter()
        .map(|label| {
            ui.painter()
                .layout_no_wrap(label.to_string(), font.clone(), ui.visuals().text_color())
                .size()
                .x
        })
        .fold(0.0_f32, f32::max);
    let width = (text_width + 32.0).max(96.0).min(ui.available_width());
    let height = (ui.text_style_height(&egui::TextStyle::Button) + 16.0).max(36.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
        ui.horizontal_wrapped(|ui| {
            for (index, label) in labels.into_iter().enumerate() {
                let mut button = egui::Button::new(label).corner_radius(6.0).truncate();
                if index > 0 {
                    button = button.selected(index == if current == Tab::Tags { 1 } else { 2 });
                }
                let response = ui.add_sized([width, height], button);
                rects[index] = response.rect;
                if index > 0 {
                    reveal::mark(ui, label, response.rect.expand(3.0));
                }
                if response.clicked() {
                    clicked(index);
                }
            }
        });
    });
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_jump_selects_the_tab_once_without_opening_creation() {
        for (key, from, to) in [
            ("tags.auto_section", Tab::Tags, Tab::AutoTag),
            ("tags.section", Tab::AutoTag, Tab::Tags),
        ] {
            let ctx = egui::Context::default();
            for jump in [true, false] {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    reveal::scope(ui, Some(reveal::Target::new(key, None, jump)), |ui| {
                        let actions = show(ui, from);
                        assert!(actions.tab == jump.then_some(to));
                        assert!(!actions.add);
                        assert_eq!(reveal::highlight(ui).is_some(), jump);
                    });
                    assert!(reveal::jump_key(ui).is_none());
                });
            }
        }
    }

    #[test]
    fn toolbar_uses_equal_sizes_and_wraps_instead_of_overflowing() {
        for width in [240.0, 640.0] {
            let ctx = egui::Context::default();
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(width);
                let rects = buttons(ui, ["Add tag", "Tags", "Auto-tag"], Tab::Tags, |_| {});
                assert!(ui.min_rect().width() <= width + 1.0);
                assert_eq!(rects[0].size(), rects[1].size());
                assert_eq!(rects[1].size(), rects[2].size());
                assert!(rects[1].left() - rects[0].right() >= 11.9);
                if width > 300.0 {
                    assert!(rects[2].left() - rects[1].right() >= 11.9);
                } else {
                    assert!(rects[2].top() - rects[0].bottom() >= 11.9);
                }
            });
        }
    }
}
