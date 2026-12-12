//! Left panel: what to list, the report format and destination, and sorting.
use super::chrome::{self, group_rule, group_title, hint, learn_more};
use super::*;
use crate::ui::components::settings_ui::{self as kit, SettingsIcon};
use crate::ui::theme;

pub(super) fn render(ui: &mut egui::Ui, state: &mut FolderExportState) {
    chrome::panel_title(ui, &t!("export_listing.settings"));
    ui.add_space(8.0);
    // The scrollbar track blends into the panel instead of a dark gutter.
    ui.visuals_mut().extreme_bg_color = theme::settings_colors(ui.ctx()).sidebar;
    egui::ScrollArea::vertical()
        .id_salt("export_settings")
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            // Leave room for the scrollbar so controls never sit under it.
            ui.set_width(ui.available_width() - 4.0);
            contents(ui, state);
            group_rule(ui);
            output(ui, state);
            group_rule(ui);
            super::sorting::render(ui, state);
        });
}

fn contents(ui: &mut egui::Ui, state: &mut FolderExportState) {
    let colors = theme::settings_colors(ui.ctx());
    group_title(ui, SettingsIcon::Folders, &t!("export_listing.contents"));
    ui.radio_value(&mut state.selected_only, false, t!("export_listing.all"));
    ui.add_enabled_ui(!state.selected_paths.is_empty(), |ui| {
        ui.radio_value(
            &mut state.selected_only,
            true,
            t!(
                "export_listing.selected",
                count = state.selected_paths.len()
            ),
        );
    });
    ui.add_space(2.0);
    ui.label(t!("export_listing.include"));
    let label = |contents| match contents {
        Contents::Both => t!("export_listing.both"),
        Contents::Files => t!("export_listing.files"),
        Contents::Folders => t!("export_listing.folders"),
    };
    egui::ComboBox::from_id_salt("export_contents")
        .width(ui.available_width())
        .selected_text(label(state.options.contents))
        .show_ui(ui, |ui| {
            for contents in [Contents::Both, Contents::Files, Contents::Folders] {
                ui.selectable_value(&mut state.options.contents, contents, label(contents));
            }
        });
    if ui
        .checkbox(&mut state.options.recursive, t!("export_listing.recursive"))
        .changed()
        && state.options.recursive
    {
        if let Some(column) = state
            .options
            .columns
            .iter_mut()
            .find(|column| column.field == Field::RelativePath)
        {
            column.enabled = true;
        }
    }
    if state.options.recursive {
        hint(
            ui,
            SettingsIcon::Info,
            colors.secondary,
            &t!("export_listing.links_hint"),
        );
    }
    ui.checkbox(
        &mut state.options.calculate_sizes,
        t!("export_listing.calculate_sizes"),
    );
    if state.options.calculate_sizes {
        hint(
            ui,
            SettingsIcon::Warning,
            colors.warning,
            &t!("export_listing.sizes_slow"),
        );
    }
    let recursive = state.options.recursive;
    learn_more(ui, "export_contents_details", |ui| {
        hint(
            ui,
            SettingsIcon::Info,
            colors.secondary,
            &t!("export_listing.sizes_reuse"),
        );
        if !recursive {
            hint(
                ui,
                SettingsIcon::Info,
                colors.secondary,
                &t!("export_listing.links_hint"),
            );
        }
    });
}

fn output(ui: &mut egui::Ui, state: &mut FolderExportState) {
    let colors = theme::settings_colors(ui.ctx());
    group_title(ui, SettingsIcon::Document, &t!("export_listing.output"));
    ui.label(t!("export_listing.format"));
    let labels = ["CSV", "TSV", "TXT", "HTML"];
    let formats = [Format::Csv, Format::Tsv, Format::Text, Format::Html];
    let selected = formats
        .iter()
        .position(|format| *format == state.options.format)
        .unwrap_or(0);
    if let Some(index) = kit::segmented_choice(ui, &labels, selected) {
        state.options.format = formats[index];
    }
    if state.options.format == Format::Csv {
        ui.label(t!("export_listing.separator"));
        let label = |separator| match separator {
            CsvSeparator::Comma => t!("export_listing.comma"),
            CsvSeparator::Semicolon => t!("export_listing.semicolon"),
        };
        egui::ComboBox::from_id_salt("export_separator")
            .width(ui.available_width())
            .selected_text(label(state.options.csv_separator))
            .show_ui(ui, |ui| {
                for separator in [CsvSeparator::Comma, CsvSeparator::Semicolon] {
                    ui.selectable_value(
                        &mut state.options.csv_separator,
                        separator,
                        label(separator),
                    );
                }
            });
    }
    if state.options.format == Format::Text && state.options.recursive {
        ui.checkbox(&mut state.options.tree, t!("export_listing.tree"));
    }
    ui.add_space(2.0);
    ui.label(t!("export_listing.destination"));
    ui.radio_value(&mut state.clipboard, false, t!("export_listing.file"));
    ui.radio_value(&mut state.clipboard, true, t!("export_listing.clipboard"));
    if state.clipboard && state.options.format == Format::Html {
        hint(
            ui,
            SettingsIcon::Info,
            colors.secondary,
            &t!("export_listing.html_clipboard"),
        );
    }
}
