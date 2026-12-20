//! Shared presentation for the dashboard and MTT drag confirmations.
use super::display_paths;
use crate::infrastructure::copy_engine::{CopyOperation, OutcomeKind};
use crate::infrastructure::delete_engine::confirmation::Kind;
use crate::ui::{components::settings_ui, theme};
use eframe::egui::{self, Color32, RichText, Ui};
use mtt_copy_engine::PauseState;
use rust_i18n::t;
pub(super) use settings_ui::SettingsIcon as Icon;
mod interaction;
mod selection;
pub(in crate::ui::components) use crate::ui::held_keys::reserve_activation_keys;
pub(crate) use interaction::filter_held_keys;
pub(in crate::ui::components) use interaction::{consume_escape, decision_clicked};
pub(super) use interaction::{decision_scope, had_visible_focus};
use selection::items;
pub(in crate::ui::components) use selection::{visible_entries, Selection};
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering::Relaxed,
};

pub(super) struct Heading {
    pub title: String,
    pub icon: Icon,
    pub color: Color32,
}

impl Heading {
    pub fn operation(ctx: &egui::Context, job: &CopyOperation) -> Self {
        let colors = theme::settings_colors(ctx);
        let p = &job.progress;
        let deletion = job.deletion.as_ref();
        let permanent = deletion.is_some_and(|d| d.permanently || d.permanent_phase.load(Relaxed));
        let mut icon = if permanent {
            Icon::Delete
        } else if deletion.is_some() {
            Icon::RecycleBin
        } else if job.moving {
            Icon::Transfer
        } else {
            Icon::Copy
        };
        let mut color = colors.icon;
        let title = if let Some(outcome) = job.outcome() {
            match (outcome.kind, deletion.is_some(), job.moving) {
                (OutcomeKind::Completed, true, _) => t!("delete_engine.completed"),
                (OutcomeKind::Cancelled, true, _) => t!("delete_engine.cancelled_title"),
                (OutcomeKind::Failed, true, _) => t!("delete_engine.failed_title"),
                (OutcomeKind::Completed, _, true) => t!("move_engine.completed"),
                (OutcomeKind::Cancelled, _, true) => t!("move_engine.cancelled_title"),
                (OutcomeKind::Failed, _, true) => t!("move_engine.failed_title"),
                (OutcomeKind::Completed, _, _) => t!("copy_engine.completed"),
                (OutcomeKind::Cancelled, _, _) => t!("copy_engine.cancelled_title"),
                (OutcomeKind::Failed, _, _) => t!("copy_engine.failed_title"),
            }
        } else if p.is_cancelled() {
            t!("copy_engine.cancelling")
        } else if let Some(d) = deletion {
            match d.confirmation.pending_info().map(|(_, kind)| kind) {
                Some(Kind::Recycle) => t!("delete_engine.confirm_recycle"),
                Some(kind) => {
                    color = colors.error;
                    icon = Icon::Delete;
                    if kind == Kind::EmptyRecycleBin {
                        t!("delete_engine.confirm_empty_recycle_bin")
                    } else {
                        t!("delete_engine.permanent")
                    }
                }
                None if permanent => t!("delete_engine.deleting"),
                None => t!("delete_engine.recycling"),
            }
        } else if p.conflicts.pending().is_some() {
            icon = Icon::Warning;
            color = colors.warning;
            t!("operation_ui.conflict")
        } else {
            match p.pause_state() {
                PauseState::Paused => {
                    icon = Icon::Pause;
                    t!("copy_engine.paused")
                }
                PauseState::Pausing => t!("copy_engine.pausing"),
                _ if !p.copying.load(Relaxed) && job.moving => t!("move_engine.preparing"),
                _ if !p.copying.load(Relaxed) => t!("copy_engine.preparing"),
                _ if super::TransferWork::read(job).verifying() => t!("copy_engine.verifying"),
                _ if job.moving => t!("move_engine.moving"),
                _ => t!("copy_engine.copying"),
            }
        };
        Self {
            title: title.into_owned(),
            icon,
            color,
        }
    }

    pub fn show(&self, ui: &mut Ui, auto_tooltip: bool) -> egui::Response {
        icon(ui, self.icon, 19., self.color);
        ui.add(
            egui::Label::new(
                RichText::new(&self.title)
                    .strong()
                    .text_style(egui::TextStyle::Button),
            )
            .truncate()
            .show_tooltip_when_elided(auto_tooltip)
            .selectable(false),
        )
    }
}

pub(super) fn icon(ui: &mut Ui, id: Icon, size: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        settings_ui::paint_icon(ui.painter(), id, rect.center(), size, color);
    }
}

pub(super) fn divider(ui: &mut Ui) {
    ui.add_space(6.);
    ui.separator();
    ui.add_space(6.);
}

/// Leave room for the full hover width only when a scrollbar is present.
pub(in crate::ui::components) fn reserve_scrollbar(ui: &mut Ui) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating_allocated_width = scroll.bar_width + 8.;
}

pub(super) fn footer(ui: &mut Ui, actions: impl FnOnce(&mut Ui)) {
    divider(ui);
    button_row(ui, actions);
}

pub(super) fn button_row(ui: &mut Ui, actions: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        let padding = if ui.available_width() < 360. { 6. } else { 12. };
        ui.spacing_mut().button_padding = egui::vec2(padding, 6.);
        ui.spacing_mut().interact_size.y = 32.;
        let height = ui.text_style_height(&egui::TextStyle::Button).ceil() + 12.;
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), height.max(32.)),
            egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
            actions,
        );
    });
}

pub(in crate::ui::components) fn action_colors(ui: &Ui, destructive: bool) -> (Color32, Color32) {
    let c = theme::settings_colors(ui.ctx());
    let fill = if destructive { c.error } else { c.accent };
    let text = if destructive {
        if fill.intensity() > 0.5 {
            Color32::BLACK
        } else {
            Color32::WHITE
        }
    } else {
        theme::accent_text_color(ui.ctx())
    };
    (fill, text)
}

pub(super) fn action(ui: &mut Ui, label: &str, destructive: bool, enabled: bool) -> egui::Response {
    let (fill, text) = action_colors(ui, destructive);
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(label).strong().color(text))
            .fill(fill)
            .corner_radius(6.),
    );
    if response.has_focus() || response.hovered() {
        settings_ui::paint_focus_outline(ui, response.rect, 6.);
    }
    response
}

pub(super) fn expander(ui: &mut Ui, id: egui::Id, expanded: bool, label: &str) -> bool {
    let icon = if expanded {
        Icon::Up
    } else {
        Icon::ChevronRight
    };
    let button = settings_ui::ToolButton::new(icon, label);
    let width = ui
        .painter()
        .layout_no_wrap(
            label.to_owned(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + 40.;
    // Adding details above this button changes the parent's automatic ids.
    ui.scope_builder(egui::UiBuilder::new().id(id.with("toggle")), |ui| {
        let response = if width <= ui.available_width() {
            button.label(label).show(ui)
        } else {
            button.show(ui)
        };
        decision_clicked(ui, &response)
    })
    .inner
}

pub(super) fn notice(ui: &mut Ui, color: Color32, message: &str) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.10))
        .corner_radius(6.)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_top(|ui| {
                icon(ui, Icon::Warning, 18., color);
                ui.add(egui::Label::new(message).wrap());
            });
        });
}

pub(super) fn path_row(ui: &mut Ui, id: Icon, label: &str, path: &Path) {
    ui.horizontal(|ui| {
        icon(ui, id, 16., theme::settings_colors(ui.ctx()).icon);
        path_text(ui, label, path);
    });
}

fn path_text(ui: &mut Ui, label: &str, path: &Path) {
    ui.label(RichText::new(label).color(theme::settings_colors(ui.ctx()).secondary));
    let full = display_paths::text(&path.to_string_lossy());
    ui.add(egui::Label::new(full).truncate());
}

// These rows supply a full-path tooltip, even when the filename fits.
pub(in crate::ui::components) fn filename_label(name: impl Into<egui::WidgetText>) -> egui::Label {
    egui::Label::new(name)
        .truncate()
        .show_tooltip_when_elided(false)
}

pub(super) fn item_row(ui: &mut Ui, label: &str, path: &Path, is_dir: Option<bool>) {
    ui.horizontal(|ui| {
        selection::item_icon(ui, path, is_dir);
        path_text(ui, label, path);
    });
}

pub(super) fn item_name(ui: &mut Ui, path: &Path, selection: Selection<'_>) {
    ui.horizontal(|ui| {
        selection::item_icon(ui, path, selection.known_type(path));
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        ui.add(filename_label(name))
            .on_hover_text(display_paths::text(&path.to_string_lossy()));
    });
}

pub(super) fn paths(ui: &mut Ui, job: &CopyOperation, selection: Selection<'_>) {
    if let Some(source) = &job.source_label {
        path_row(
            ui,
            Icon::Folder,
            &t!("copy_engine.source"),
            Path::new(&source.localized(&rust_i18n::locale())),
        );
    } else if let [source] = job.sources.as_slice() {
        item_row(
            ui,
            &t!("copy_engine.source"),
            source,
            selection.known_type(source),
        );
    } else if !job.sources.is_empty() {
        let label = t!("operation_ui.selection", count = job.sources.len());
        ui.collapsing(label, |ui| items(ui, &job.sources, true, selection));
    }
    if !job.destination.as_os_str().is_empty() {
        path_row(
            ui,
            Icon::Transfer,
            &t!("copy_engine.destination"),
            &job.destination,
        );
    }
}

pub(in crate::ui::components) fn drag_move(
    ui: &mut Ui,
    paths: &[PathBuf],
    parent: Option<&Path>,
    destination: &Path,
    selection: Selection<'_>,
) -> (bool, bool) {
    let heading = Heading {
        title: t!("drag_drop.confirm_move_title").into_owned(),
        icon: Icon::Transfer,
        color: theme::settings_colors(ui.ctx()).icon,
    };
    ui.horizontal(|ui| heading.show(ui, true));
    divider(ui);
    let message = if paths.len() == 1 {
        t!("drag_drop.confirm_move_summary_one")
    } else {
        t!("drag_drop.confirm_move_summary_many", count = paths.len())
    };
    confirmation(
        ui,
        &message,
        None,
        paths,
        Some(destination),
        parent,
        selection,
    );
    let mut result = (false, false);
    footer(ui, |ui| {
        let confirm = action(ui, &t!("drag_drop.confirm_move_confirm"), false, true);
        result.0 = decision_clicked(ui, &confirm);
        let cancel = ui.button(t!("drag_drop.confirm_move_cancel"));
        if !confirm.has_focus() && !cancel.has_focus() {
            cancel.request_focus();
        }
        result.1 = decision_clicked(ui, &cancel);
    });
    result
}

pub(super) fn confirmation(
    ui: &mut Ui,
    question: &str,
    warning: Option<&str>,
    paths: &[PathBuf],
    destination: Option<&Path>,
    source: Option<&Path>,
    selection: Selection<'_>,
) {
    let c = theme::settings_colors(ui.ctx());
    let prompt = |ui: &mut Ui| {
        ui.label(RichText::new(question).strong());
        if let Some(warning) = warning {
            ui.add_space(6.);
            notice(ui, c.error, warning);
        }
    };
    // When the card scrolls to Cancel, keep the destructive prompt next
    // to the buttons instead of leaving it above the visible selection.
    let compact = warning.is_some() && ui.clip_rect().height() < 360.;
    if !compact {
        prompt(ui);
        ui.add_space(8.);
    }
    if let Some(source) = source {
        path_row(ui, Icon::Folder, &t!("copy_engine.source"), source);
    }
    if let Some(dest) = destination {
        path_row(ui, Icon::Transfer, &t!("copy_engine.destination"), dest);
    }
    if !paths.is_empty() {
        ui.add_space(8.);
        ui.label(
            RichText::new(t!("operation_ui.selection", count = paths.len())).color(c.secondary),
        );
        egui::Frame::new()
            .inner_margin(8)
            .corner_radius(6.)
            .fill(c.control)
            .show(ui, |ui| {
                items(ui, paths, source.is_none() && paths.len() > 1, selection)
            });
    }
    if compact {
        ui.add_space(8.);
        prompt(ui);
    }
}
