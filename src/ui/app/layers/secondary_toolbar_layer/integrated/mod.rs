//! Commands hosted by the navigation caption when the tabs are docked.
use super::{
    actions, details_button, handle_details_button, layout_buttons, lock_button, view_zoom_controls,
};
use crate::app::{shortcuts::ShortcutAction, ImageViewerApp};
use crate::domain::file_entry::ViewMode;
use crate::ui::{
    svg_icons::SvgIconManager,
    theme,
    toolbar::{ToolbarAction, ToolbarLayout},
};
use eframe::egui::{self, Rect, Ui};
use rust_i18n::t;

mod items;
mod layout;
mod popup;
mod sort;
#[cfg(test)]
mod tests;

pub(in crate::ui) use layout::Caption;
use layout::{Layout, Menus};
pub(in crate::ui::app) use popup::owns_input;
use popup::{icon_button, Menu, Page};

fn icon(page: Page, view: ViewMode) -> &'static str {
    match page {
        Page::Actions => "folder",
        Page::Sort => "sort",
        Page::View => items::view_icon(view),
        _ => unreachable!("only main menus have caption icons"),
    }
}

fn trigger(
    ui: &mut Ui,
    icons: &mut SvgIconManager,
    page: Page,
    view: ViewMode,
    width: f32,
    label: Option<&std::sync::Arc<egui::Galley>>,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(egui::vec2(width, 28.0));
    let response = ui.interact(rect, page.button_id(), egui::Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), page.id());
    let visuals = ui.style().interact(&response);
    if open || response.hovered() || response.has_focus() || response.is_pointer_button_down_on() {
        let fill = if open {
            theme::selection_hover_color(ui.ctx())
        } else {
            visuals.weak_bg_fill
        };
        ui.painter().rect_filled(rect, 4.0, fill);
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect,
                4.0,
                ui.visuals().selection.stroke,
                egui::StrokeKind::Inside,
            );
        }
    }
    let color = theme::text_color(ui.ctx());
    if page == Page::More {
        for x in [-6.0, 0.0, 6.0] {
            ui.painter()
                .circle_filled(rect.center() + egui::vec2(x, 0.0), 1.5, color);
        }
    } else {
        let center = egui::pos2(rect.left() + 14.0, rect.center().y);
        if let Some(image) = icons.get_icon(ui.ctx(), icon(page, view), 36, color.to_array()) {
            ui.painter().image(
                image.id(),
                Rect::from_center_size(center, egui::Vec2::splat(18.0)),
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        if let Some(text) = label {
            ui.painter().galley(
                egui::pos2(rect.left() + 28.0, center.y - text.size().y * 0.5),
                text.clone(),
                color,
            );
        }
        let arrow = egui::pos2(rect.right() - 9.0, center.y);
        ui.painter().line(
            vec![
                arrow + egui::vec2(-3.5, -1.5),
                arrow + egui::vec2(0.0, 2.0),
                arrow + egui::vec2(3.5, -1.5),
            ],
            egui::Stroke::new(1.5, theme::secondary_text_color(ui.ctx())),
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            ui.is_enabled(),
            page.label().as_ref(),
        )
    });
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if label.is_none() && !open {
        response.on_hover_text(page.label())
    } else {
        response
    }
}

fn overflow(
    menu: &mut Menu<'_>,
    app: &mut ImageViewerApp,
    layout: Layout,
) -> Option<ToolbarAction> {
    if !layout.hidden {
        for page in Page::MAIN {
            let row = icon_button(
                menu.ui,
                &mut app.svg_icon_manager,
                icon(page, app.view_mode),
                &page.label(),
            );
            menu.branch(page, row, "", true);
        }
        if !layout.quick {
            menu.separator();
            let label = if app.dual_panel_enabled {
                t!("secondary_toolbar.dual_panel_disable")
            } else {
                t!("secondary_toolbar.dual_panel_enable")
            };
            let dual = icon_button(menu.ui, &mut app.svg_icon_manager, "dual_panel", &label)
                .shortcut_text(app.shortcuts.label(ShortcutAction::ToggleDualPanel))
                .selected(app.dual_panel_enabled);
            if menu.item(dual, true) {
                app.dual_panel_toggle();
            }
            let search = icon_button(
                menu.ui,
                &mut app.svg_icon_manager,
                "search_computer",
                &t!("settings.shortcut_global_search"),
            )
            .shortcut_text(app.shortcuts.label(ShortcutAction::GlobalSearch))
            .selected(app.global_search.active);
            if menu.item(search, true) {
                app.toggle_global_search();
            }
        }
    }
    if !layout.navigation {
        if !layout.hidden {
            menu.separator();
        }
        let available = [app.can_go_back(), app.can_go_forward(), app.can_go_up()];
        return items::navigation(
            menu,
            &mut app.svg_icon_manager,
            &app.shortcuts,
            available,
            app.renaming_state.is_some(),
        );
    }
    None
}

fn contents(
    menu: &mut Menu<'_>,
    app: &mut ImageViewerApp,
    layout: Layout,
) -> Option<ToolbarAction> {
    match menu.page {
        Page::More => return overflow(menu, app, layout),
        Page::Actions => {
            let can = actions::availability(app);
            let media = app.should_show_secondary_toolbar_media_play_button();
            let action =
                items::actions(menu, &mut app.svg_icon_manager, &app.shortcuts, can, media);
            actions::execute_action(action, app);
        }
        Page::Sort | Page::Group | Page::Folders => sort::show(menu, app),
        Page::View | Page::Grid => {
            let grid = app.effective_grid_preferences().layout;
            match items::view(
                menu,
                &mut app.svg_icon_manager,
                app.view_mode,
                grid,
                app.navigation_state.is_computer_view,
                app.current_folder_locked,
            ) {
                Some(items::ViewChange::Grid(layout)) => app.choose_grid_layout(layout),
                Some(items::ViewChange::Mode(mode)) => {
                    app.change_view_mode(mode);
                }
                None => {}
            }
        }
    }
    None
}

pub(in crate::ui::app::layers) fn show(
    ui: &mut Ui,
    app: &mut ImageViewerApp,
) -> (Ui, ToolbarLayout, Option<ToolbarAction>) {
    let mut caption = Caption::new(
        ui,
        &mut app.svg_icon_manager,
        &app.shortcuts,
        layout_buttons::LayoutButtons {
            sidebar_mode: app.explorer_preferences.sidebar_mode,
            dual_panel: app.dual_panel_enabled,
        },
        app.explorer_preferences.hide_command_bar,
    );
    let layout = caption.layout;
    let commands = &mut caption.commands;
    let mut action = None;
    let pages = match layout.menus {
        Menus::Hidden => &[][..],
        Menus::More => &[Page::More][..],
        _ => &Page::MAIN[..],
    };
    for (i, (&page, width)) in pages.iter().zip(layout.menus.widths()).enumerate() {
        let text = caption
            .labels
            .as_ref()
            .filter(|_| matches!(layout.menus, Menus::Labels(_)))
            .map(|labels| &labels[i]);
        let button = trigger(
            commands,
            &mut app.svg_icon_manager,
            page,
            app.view_mode,
            width,
            text,
        );
        popup::show(&button, page, |menu| action = contents(menu, app, layout));
    }

    if pages.len() == 3 {
        let (divider, _) =
            commands.allocate_exact_size(egui::vec2(layout::DIVIDER, 24.0), egui::Sense::hover());
        commands.painter().vline(
            divider.center().x,
            divider.y_range(),
            commands.visuals().widgets.noninteractive.bg_stroke,
        );
    }
    if !layout.hidden {
        lock_button::show(commands, app);
        if layout.quick {
            view_zoom_controls::dual_panel(commands, app);
            view_zoom_controls::global_search(commands, app);
        }
        let details = details_button(
            commands,
            &mut app.svg_icon_manager,
            app.show_preview_panel,
            &app.shortcuts,
        );
        handle_details_button(app, details);
    }
    let (fields, layout, button) = caption.into_fields();
    (fields, layout, action.or(button))
}
