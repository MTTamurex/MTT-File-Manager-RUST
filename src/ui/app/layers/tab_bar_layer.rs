use crate::app::ImageViewerApp;
use crate::ui::components::media_preview::MediaPreview;
use crate::ui::tab_bar::{self, MainTabs, TabBarAction};
use eframe::egui;

pub(crate) fn render_tab_bar_layer(app: &mut ImageViewerApp, root_ui: &mut egui::Ui) {
    let ctx = root_ui.ctx().clone();
    tab_bar::detach::sample_pointer(&ctx, app.native_hwnd);
    crate::app::operations::tabs::render_transfer_progress(&ctx);
    if app.tab_preferences.layout.vertical {
        // Keep the navigation bar and Quick Access widget IDs stable.
        root_ui.skip_ahead_auto_ids(1);
        return;
    }
    let action = egui::Panel::top("tab_bar_panel")
        .show_separator_line(false)
        .exact_size(36.0)
        .frame(egui::Frame::NONE.fill(crate::ui::theme::effects::tab_strip(root_ui)))
        .show(root_ui, |ui| {
            tab_bar::render_tab_bar(ui, &mut main_tabs(app))
        })
        .inner;
    dispatch(app, &ctx, action);
}

pub(in crate::ui::app) fn main_tabs(app: &mut ImageViewerApp) -> MainTabs<'_> {
    let (playing, muted) = if let Some(MediaPreview::Video(player)) = &app.media_preview {
        let state = player.get_state();
        (state.is_playing, state.is_muted)
    } else {
        (false, false)
    };
    MainTabs {
        manager: &app.tab_manager,
        tags: &app.tag_definitions,
        pinned_folders: &app.pinned_folders,
        live_path: &app.navigation_state.current_path,
        tree: &app.sidebar_tree,
        auto_expand_tree: app.auto_expand_folder_tree,
        svg_icons: &mut app.svg_icon_manager,
        computer_icon: app.cache_manager.computer_icon.as_ref(),
        icon_loader: &mut app.item_icon_loader,
        playing_tab: app.media_preview_owner_tab_id.filter(|_| playing),
        muted,
        dragging_items: app.is_item_dragging,
    }
}

pub(in crate::ui::app) fn dispatch(
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    action: TabBarAction,
) {
    match action {
        TabBarAction::ToggleMute(_) => {
            if let Some(MediaPreview::Video(player)) = &mut app.media_preview {
                player.toggle_mute();
            }
        }
        TabBarAction::SwitchTab(idx) => {
            if idx != app.tab_manager.active_tab {
                app.sync_to_tab();
                app.tab_manager.switch_to(idx);
                app.sync_from_tab();
                app.update_video_visibility();
                app.save_preferences();
            }
        }
        TabBarAction::MoveTab { from, gap } => {
            app.sync_to_tab();
            if app.tab_manager.move_tab_to_gap(from, gap) {
                app.save_preferences();
            }
        }
        TabBarAction::NewTab => app.create_default_main_tab(),
        TabBarAction::FindTab => tab_bar::dialogs::open_finder(app),
        TabBarAction::ToggleCompact => {
            let layout = &mut app.tab_preferences.layout;
            layout.compact = !layout.compact;
            app.save_tab_layout(false);
            ctx.request_repaint();
        }
        TabBarAction::CloseTab(idx) => app.close_main_tab(idx),
        TabBarAction::DetachTab(idx) => app.detach_main_tab(idx),
        TabBarAction::DropItemsTo(folder) => app.drop_dragged_items_into(&folder),
        TabBarAction::OpenDraggedFolders => app.open_dragged_folders_in_new_tabs(None),
        TabBarAction::Context(index, action) => app.main_tab_action(index, action),
        TabBarAction::CloseApp => app.request_window_close(ctx),
        TabBarAction::ToggleMaximize => {
            let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
        }
        TabBarAction::Minimize => {
            app.dismiss_context_menu();
            crate::infrastructure::windows::window_subclass::freeze_layout(
                app.layout.sidebar_left_width,
                app.layout.sidebar_right_width,
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        TabBarAction::None => {}
    }
}
