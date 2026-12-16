//! Collapsible side panel with the advanced filters, grouped by what they
//! restrict. Hiding the panel keeps every filter as it is.

mod date_input;
mod tag_picker;

use super::filters;
use super::layout::CONTROL_HEIGHT;
use crate::app::state::ImageViewerApp;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, RichText};
use rust_i18n::t;

const PADDING: f32 = 12.0;
const GROUP_ICON_SIZE: f32 = 14.0;
const GROUP_TITLE_SIZE: f32 = 12.5;
const LABEL_SIZE: f32 = 12.0;

/// Closes the panel's popups, for when the panel or the window goes away.
pub(super) fn close_popups(ctx: &egui::Context) {
    tag_picker::close(ctx);
    super::keyboard::clear_filter_focus(ctx);
}

pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp, rect: egui::Rect) {
    let colors = theme::settings_colors(ui.ctx());
    ui.painter().rect_filled(rect, 0.0, colors.sidebar);
    ui.painter().vline(
        rect.right() + 0.5,
        rect.y_range(),
        egui::Stroke::new(1.0, colors.card_border),
    );
    let mut panel = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    panel.set_clip_rect(rect.intersect(ui.clip_rect()));
    // Scrolls on its own, so a long filter list never moves the results.
    egui::ScrollArea::vertical()
        .id_salt("global_search_filter_panel")
        .auto_shrink([false, false])
        .show(&mut panel, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::same(PADDING as i8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.spacing_mut().interact_size.y = CONTROL_HEIGHT;
                    groups(ui, app);
                });
        });
}

fn groups(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    group_title(ui, SettingsIcon::Drive, &t!("search.filter_group_location"));
    field_label(ui, &t!("search.filter_drive"));
    drive_choice(ui, app);
    separator(ui);

    group_title(ui, SettingsIcon::Tag, &t!("search.filter_group_tags"));
    field_label(ui, &t!("search.filter_tag"));
    tag_picker::render(ui, app);
    separator(ui);

    group_title(ui, SettingsIcon::Archive, &t!("search.filter_group_size"));
    field_label(ui, &t!("search.filter_min_size"));
    size_input(ui, &mut app.global_search.min_size_mb);
    field_label(ui, &t!("search.filter_max_size"));
    size_input(ui, &mut app.global_search.max_size_mb);
    separator(ui);

    group_title(
        ui,
        SettingsIcon::Calendar,
        &t!("search.filter_group_created"),
    );
    let search = &mut app.global_search;
    field_label(ui, &t!("search.filter_created_after"));
    if date_input::render(
        ui,
        &mut search.created_after_text,
        &mut search.created_after_input_format,
    ) {
        search.created_after = super::date_filter::date_input_to_unix_ts(
            &search.created_after_text,
            search.created_after_input_format,
        );
    }
    field_label(ui, &t!("search.filter_created_before"));
    if date_input::render(
        ui,
        &mut search.created_before_text,
        &mut search.created_before_input_format,
    ) {
        search.created_before = super::date_filter::date_input_to_unix_ts_end_of_day(
            &search.created_before_text,
            search.created_before_input_format,
        );
    }

    ui.add_space(10.0);
    let any_active = !search.active_filters().is_empty();
    let colors = theme::settings_colors(ui.ctx());
    let reset = ui.add_enabled(
        any_active,
        egui::Button::new(RichText::new(t!("search.reset_filters")).color(colors.text))
            .fill(egui::Color32::TRANSPARENT)
            .stroke(egui::Stroke::new(1.0, colors.card_border))
            .corner_radius(super::layout::CONTROL_RADIUS)
            .min_size(egui::vec2(ui.available_width(), CONTROL_HEIGHT)),
    );
    if reset.clicked() {
        search.reset_advanced_filters();
    }
}

fn group_title(ui: &mut egui::Ui, icon: SettingsIcon, title: &str) {
    let colors = theme::settings_colors(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) =
            ui.allocate_exact_size(egui::Vec2::splat(GROUP_ICON_SIZE), egui::Sense::hover());
        settings_ui::paint_icon(
            ui.painter(),
            icon,
            rect.center(),
            GROUP_ICON_SIZE,
            colors.secondary,
        );
        ui.label(
            RichText::new(title)
                .size(GROUP_TITLE_SIZE)
                .strong()
                .color(colors.text),
        );
    });
}

fn field_label(ui: &mut egui::Ui, label: &str) {
    let colors = theme::settings_colors(ui.ctx());
    ui.add(
        egui::Label::new(
            RichText::new(label)
                .size(LABEL_SIZE)
                .color(colors.secondary),
        )
        .truncate(),
    );
}

fn separator(ui: &mut egui::Ui) {
    ui.add_space(6.0);
    let color = theme::settings_colors(ui.ctx()).separator;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, (1.0, color));
    ui.add_space(6.0);
}

fn drive_choice(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    app.global_search.ensure_filter_cache(
        app.tag_assignments_normalized.as_ref(),
        app.tag_assignments_epoch,
        &app.expanded_global_tag_filter(),
    );
    // A virtual Everything list has no local results to take drives from;
    // Everything indexes every drive, so offer the system's drives.
    let available = if app.global_search.everything_view.is_active() {
        filters::drives_from_mask(
            crate::infrastructure::windows::drives::get_logical_drives_bitmask(),
        )
    } else {
        app.global_search.cached_available_drives.clone()
    };
    let drives = filters::drive_choices(&available, app.global_search.drive_filter);
    let search = &mut app.global_search;
    // The ID includes the drives so egui creates a fresh popup (no cached
    // size) whenever the drive list changes.
    egui::ComboBox::from_id_salt(egui::Id::new("global_search_drive_filter").with(&drives))
        .width(ui.available_width())
        .height(800.0)
        .selected_text(match search.drive_filter {
            Some(drive) => format!("{drive}:\\"),
            None => t!("search.all_drives").into_owned(),
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut search.drive_filter, None, t!("search.all_drives"));
            for drive in drives {
                ui.selectable_value(&mut search.drive_filter, Some(drive), format!("{drive}:\\"));
            }
        });
}

/// Megabytes; zero means no limit.
fn size_input(ui: &mut egui::Ui, value: &mut Option<u64>) {
    let mut megabytes = value.unwrap_or(0);
    let any = t!("search.filter_size_any").into_owned();
    let response = ui.add_sized(
        [ui.available_width(), CONTROL_HEIGHT],
        egui::DragValue::new(&mut megabytes)
            .range(0..=10_000_000u64)
            .speed(1)
            .custom_formatter(move |number, _| {
                if number <= 0.0 {
                    any.clone()
                } else {
                    format!("{number} MB")
                }
            })
            .custom_parser(parse_megabytes),
    );
    super::keyboard::track_filter_focus(&response);
    if response.changed() {
        *value = (megabytes > 0).then_some(megabytes);
    }
}

/// Whole megabytes typed with or without the unit; anything else (such as
/// the "Any" label) means no limit.
fn parse_megabytes(text: &str) -> Option<f64> {
    let digits: String = text
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Some(digits.parse::<f64>().unwrap_or(0.0))
}

#[cfg(test)]
mod tests {
    use super::{date_input, egui, parse_megabytes, size_input};
    use crate::app::global_search_state::{GlobalSearchState, RowOrder};
    use crate::app::shortcuts::ShortcutBindings;
    use crate::ui::global_search_overlay::{keyboard, layout};

    #[test]
    fn sizes_parse_whole_megabytes_only() {
        assert_eq!(parse_megabytes("250 MB"), Some(250.0));
        assert_eq!(parse_megabytes(" 1.5"), Some(1.0));
        assert_eq!(parse_megabytes("Any"), Some(0.0));
    }

    #[test]
    fn interrupted_filter_keeps_delete_away_from_selected_files() {
        use egui::{Event, Key, Modifiers};
        for date in [true, false] {
            let ctx = egui::Context::default();
            let (tx, _) = std::sync::mpsc::channel();
            let (_, rx) = std::sync::mpsc::channel();
            let mut search = GlobalSearchState::new(tx, rx);
            search.results.push(mtt_search_protocol::SearchResultItem {
                name: "file.txt".into(),
                full_path: "source/file.txt".into(),
                is_dir: false,
                size: 1,
            });
            search.select_single_result(0);
            let mut point = egui::Pos2::ZERO;
            let mut editor = None;
            for step in 0..15 {
                let events = match step {
                    4 | 5 => vec![
                        Event::PointerMoved(point),
                        Event::PointerButton {
                            pos: point,
                            button: egui::PointerButton::Primary,
                            pressed: step == 4,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    11..=13 => vec![Event::Key {
                        key: Key::Delete,
                        physical_key: None,
                        pressed: step != 12,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                    _ => vec![],
                };
                let _ = ctx.run_ui(
                    egui::RawInput {
                        events,
                        ..Default::default()
                    },
                    |_| {
                        let covered = (7..11).contains(&step);
                        if covered {
                            egui::Modal::new(egui::Id::new("operation")).show(&ctx, |ui| {
                                ui.button("Cancel").request_focus();
                            });
                        }
                        keyboard::sync_input_focus(&ctx, &mut search, covered);
                        if covered {
                            return;
                        }
                        layout::centered_modal_area(ctx.viewport_rect()).show(&ctx, |ui| {
                            ui.set_width(200.);
                            if date {
                                date_input::render(
                                    ui,
                                    &mut search.created_after_text,
                                    &mut search.created_after_input_format,
                                );
                            } else {
                                size_input(ui, &mut search.min_size_mb);
                            }
                            point = ui.min_rect().center();
                            if step == 6 {
                                editor = ui.memory(|m| m.focused());
                                assert!(editor.is_some());
                            }
                            if step >= 11 {
                                assert!(
                                    keyboard::selection_action(
                                        &mut search,
                                        &ShortcutBindings::default(),
                                        &ctx,
                                        &RowOrder::from(vec![0]),
                                    )
                                    .is_none(),
                                    "date={date}, step={step}"
                                );
                                assert_eq!(ui.memory(|m| m.focused()), editor);
                            }
                        });
                    },
                );
            }
        }
    }
}
