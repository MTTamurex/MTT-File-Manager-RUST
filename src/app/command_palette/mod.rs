//! Transient command discovery; execution reuses the application's existing operations.
pub(crate) mod availability;
pub(crate) mod catalog;
mod disk_analysis;
mod execution;
mod file_actions;
pub(crate) mod input_hints;
pub(crate) mod search;

use crate::app::ImageViewerApp;
use eframe::egui;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct CommandPaletteState {
    pub active: bool,
    pub query: String,
    pub selected: usize,
    pub request_focus: bool,
    pub search_composing: bool,
    pub reveal_selected: bool,
    pub pointer_position: Option<egui::Pos2>,
    pub category: Option<&'static str>,
    pub available_only: bool,
    pub selected_command: Option<catalog::Command>,
    pub details_hidden: bool,
    pub described: Option<catalog::Command>,
    pub results: search::Results,
    /// The multiple-instances setting, read once per opening: it lives in the database.
    /// A pending transfer needs no check here, since it blocks the palette itself.
    pub multiple_instances_allowed: bool,
    /// Drive root for cleanup (the single selection in This PC or the current location).
    /// Resolved once per opening and only set if the drive hosts cleanup categories.
    pub cleanup_drive: Option<PathBuf>,
    previous_focus: Option<egui::Id>,
}

impl CommandPaletteState {
    fn cleanup_available_for(&self, target_drive: Option<&str>) -> bool {
        self.cleanup_drive
            .as_deref()
            .zip(target_drive)
            .is_some_and(|(cached, target)| cached == Path::new(target))
    }

    pub fn open(&mut self, previous_focus: Option<egui::Id>) {
        *self = Self {
            active: true,
            request_focus: true,
            reveal_selected: true,
            details_hidden: self.details_hidden,
            previous_focus,
            ..Self::default()
        };
    }

    pub fn close(&mut self, ctx: &egui::Context) {
        crate::ui::held_keys::reserve_on_dismissal(ctx);
        if let Some(id) = self.previous_focus.take() {
            ctx.memory_mut(|memory| memory.request_focus(id));
        } else {
            crate::ui::command_palette::surrender_focus(ctx);
        }
        self.active = false;
        self.query.clear();
        self.selected = 0;
        ctx.request_repaint();
    }

    pub fn move_selection(&mut self, count: usize, backwards: bool) {
        if count == 0 {
            self.selected = 0;
        } else if backwards {
            self.selected = (self.selected.min(count - 1) + count - 1) % count;
        } else {
            self.selected = (self.selected.min(count - 1) + 1) % count;
        }
        self.reveal_selected = true;
    }
}

impl ImageViewerApp {
    pub(crate) fn open_command_palette(&mut self, previous_focus: Option<egui::Id>) {
        self.command_palette.open(previous_focus);
        self.command_palette.multiple_instances_allowed = self.multiple_instances_allowed();
        self.command_palette.cleanup_drive = disk_analysis::target_drive_root(
            Path::new(&self.navigation_state.current_path),
            &self.multi_selection,
        )
        .map(PathBuf::from)
        .filter(|root| Self::drive_has_cleanup_roots(root));
    }

    pub(crate) fn can_open_command_palette(&self, ctx: &egui::Context) -> bool {
        !self.command_palette_blocked()
            && !ctx.egui_wants_keyboard_input()
            && !egui::Popup::is_any_open(ctx)
            && ctx.memory(|memory| memory.top_modal_layer().is_none())
            && !crate::app::operations::tabs::transfer_pending(ctx)
    }

    pub(crate) fn command_palette_blocked(&self) -> bool {
        self.tab_navigation_blocked()
            || self.shortcut_editor.is_capturing()
            || self.is_address_editing
            || self.show_address_history_menu
            || self.pending_tag_cascade.is_some()
            || self.pending_shell_open_confirmation.is_some()
            || self.external_drop_active
            || self.update_dialog_blocks_command_palette()
    }

    fn update_dialog_blocks_command_palette(&self) -> bool {
        #[cfg(feature = "online-updates")]
        {
            self.updates.show_dialog
        }
        #[cfg(not(feature = "online-updates"))]
        {
            false
        }
    }
}

#[cfg(test)]
mod tests;
