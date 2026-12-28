use crate::app::{navigation_state::SettingsSection, ImageViewerApp};

impl ImageViewerApp {
    pub(crate) fn open_settings(&mut self, section: SettingsSection) {
        self.navigation_state.active_settings_section = section;
        self.navigation_state.show_settings_window = true;
    }

    /// Normal → Compact → Auto-hide → Normal, for the whole app.
    pub(crate) fn cycle_sidebar_mode(&mut self) {
        let prefs = &mut self.explorer_preferences;
        prefs.sidebar_mode = prefs.sidebar_mode.next();
        self.save_preferences();
    }

    pub(crate) fn toggle_command_bar(&mut self) {
        self.explorer_preferences.hide_command_bar = !self.explorer_preferences.hide_command_bar;
        self.save_command_bar_preference();
    }

    pub(crate) fn toggle_preview_panel(&mut self) {
        self.show_preview_panel = !self.show_preview_panel;
        self.tab_manager.active_mut().show_preview_panel = self.show_preview_panel;
        if self.show_preview_panel && self.needs_selected_preview_preparation() {
            self.update_selected_thumbnail();
        }
        self.update_video_visibility();
    }

    /// An auto-hidden sidebar opens over the content.
    pub(crate) fn left_sidebar_overlay_open(&self) -> bool {
        self.explorer_preferences.sidebar_mode == crate::app::sidebar_mode::SidebarMode::AutoHide
            && self.sidebar_reveal.left.is_open()
    }

    pub(crate) fn preview_panel_overlay_open(&self) -> bool {
        self.explorer_preferences.autohide_preview_panel
            && !self.show_preview_panel
            && self.sidebar_reveal.right.is_open()
    }

    /// The details panel is on screen, pinned or opened over the content.
    pub(crate) fn preview_panel_visible(&self) -> bool {
        self.show_preview_panel || self.preview_panel_overlay_open()
    }

    pub(crate) fn toggle_preview_panel_autohide(&mut self) {
        let prefs = &mut self.explorer_preferences;
        prefs.autohide_preview_panel = !prefs.autohide_preview_panel;
        self.save_preferences();
    }

    /// Opening or closing the details panel over the content changes what it
    /// shows, like the pin button does.
    pub(crate) fn preview_panel_overlay_changed(&mut self) {
        if self.preview_panel_overlay_open() && self.needs_selected_preview_preparation() {
            self.update_selected_thumbnail();
        }
        self.update_video_visibility();
    }

    /// Reloads listings after `show_hidden_files` changed.
    pub(crate) fn apply_show_hidden_change(&mut self) {
        if !self.prepare_hidden_listing_change() {
            return;
        }
        self.save_preferences();
        self.directory_cache.clear();
        if let Some(tag_id) =
            crate::domain::special_paths::tag_id_from_view_path(&self.navigation_state.current_path)
        {
            self.setup_tag_view(tag_id);
        } else {
            self.load_folder(true);
        }
        self.reload_inactive_for_hidden_change();
        self.sidebar_tree.set_show_hidden(self.show_hidden_files);
    }
}
