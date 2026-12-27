use crate::domain::special_paths::RECYCLE_BIN_VIEW_ID;
use crate::tabs::TabManager;
use crate::ui::icon_loader::IconLoader;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui::{self, Color32, Vec2};

use super::appearance::display_title_for_tab_path;
use super::{drag_dwell, tab_icon_style, TabBackgrounds, TabBarAction};

#[allow(clippy::too_many_arguments)]
pub(super) fn render_tabs(
    ui: &mut egui::Ui,
    tab_manager: &TabManager,
    tag_definitions: &rustc_hash::FxHashMap<i64, crate::domain::file_tag::FileTag>,
    pinned_folders: &[crate::domain::pinned_folder::PinnedFolder],
    live_path: &str,
    tree_state: &crate::app::state::sidebar_tree_state::SidebarTreeState,
    auto_expand_tree: bool,
    svg_icons: &mut SvgIconManager,
    computer_icon: Option<&egui::TextureHandle>,
    icon_loader: &mut IconLoader,
    media_owner_id: Option<usize>,
    is_playing: bool,
    is_muted: bool,
    is_item_dragging: bool,
    ideal_tab_width: f32,
    reveal_active: bool,
    tab_height: f32,
    tab_padding: f32,
    close_btn_size: f32,
    backgrounds: &TabBackgrounds,
    text_color: Color32,
    inactive_text: Color32,
    is_dark: bool,
) -> TabBarAction {
    let mut action = TabBarAction::None;
    let drag_id = egui::Id::new("tab_reorder_drag");
    if is_item_dragging {
        ui.ctx().data_mut(|d| d.remove::<usize>(drag_id));
    }
    let drag_src: Option<usize> = if is_item_dragging {
        None
    } else {
        ui.ctx().data(|d| d.get_temp(drag_id))
    };
    let pointer_pos = ui.ctx().input(|input| {
        input
            .pointer
            .hover_pos()
            .or_else(|| input.pointer.interact_pos())
    });
    let press_origin = ui.ctx().input(|input| input.pointer.press_origin());
    let outside_release = super::detach::released_outside(ui.ctx());
    let (primary_released, cancel_drag) = ui.ctx().input(|input| {
        let primary_released = input.pointer.primary_released();
        let cancel_drag = input.key_pressed(egui::Key::Escape)
            || !input.viewport().focused.unwrap_or(true)
            || (!input.pointer.primary_down() && !primary_released && !outside_release);
        (primary_released, cancel_drag)
    });
    let mut tab_rects = Vec::with_capacity(tab_manager.tabs.len());
    let mut source_owns_drag = false;
    let mut preview = crate::ui::tab_drag_preview::TabDragPreview::default();

    for (idx, tab) in tab_manager.tabs.iter().enumerate() {
        let paint_start = crate::ui::tab_drag_preview::TabDragPreview::begin(ui);
        let is_active = idx == tab_manager.active_tab;

        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(ideal_tab_width, tab_height),
            egui::Sense::click_and_drag(),
        );
        tab_rects.push(rect);
        if is_active && reveal_active {
            ui.scroll_to_rect(rect, None);
        }
        if drag_src == Some(idx) {
            source_owns_drag = response.dragged_by(egui::PointerButton::Primary)
                || response.drag_stopped_by(egui::PointerButton::Primary);
        }

        if response.clicked() {
            action = TabBarAction::SwitchTab(idx);
        }

        if response.middle_clicked() && !tab.pinned {
            action = TabBarAction::CloseTab(idx);
        }
        if drag_dwell::should_activate_tab_on_drag_hover(
            ui,
            egui::Id::new("drag_tab_dwell").with(idx),
            is_item_dragging,
            is_active,
            response.contains_pointer(),
        ) {
            action = TabBarAction::SwitchTab(idx);
        }
        if is_item_dragging && primary_released && response.contains_pointer() {
            let folder = if is_active {
                live_path
            } else {
                tab.path.as_str()
            };
            if !crate::domain::special_paths::is_virtual_path(folder) {
                action = TabBarAction::DropItemsTo(folder.to_owned());
            }
        }

        let drag_hovering = is_item_dragging && !is_active && response.contains_pointer();
        backgrounds.paint(
            ui,
            rect,
            &response,
            is_active,
            drag_hovering,
            is_item_dragging,
        );

        super::paint_accent(ui, rect, tab.appearance.color);
        let content_rect = rect.shrink2(Vec2::new(tab_padding, 4.0));

        let icon_size = 16.0;
        let icon_pos = content_rect.min + Vec2::new(0.0, (content_rect.height() - icon_size) / 2.0);
        let icon_rect = egui::Rect::from_min_size(icon_pos, Vec2::splat(icon_size));

        let render_size = 32;
        let (icon_name, icon_color) = tab_icon_style(&tab.path, is_active, tag_definitions);

        let native_icon = if crate::domain::special_paths::is_tag_view_path(&tab.path) {
            None
        } else if tab.is_computer_view {
            crate::ui::icon_pack::id_texture(
                ui.ctx(),
                crate::domain::icon_area::IconArea::Folders,
                crate::ui::icon_pack::IconId::Computer,
                crate::domain::file_entry::IconSize::Large,
            )
            .or_else(|| computer_icon.cloned())
        } else if tab.path == RECYCLE_BIN_VIEW_ID {
            icon_loader
                .ensure_recycle_bin_icon(ui.ctx(), crate::domain::icon_area::IconArea::Folders)
        } else {
            icon_loader.get_or_load_folder_navigation_icon(
                ui.ctx(),
                crate::domain::icon_area::IconArea::Folders,
                &tab.path,
            )
        };

        if icon_name == "tag" {
            crate::ui::tag_icon::paint_filled(
                ui.painter(),
                icon_rect.center(),
                icon_size,
                Color32::from_rgba_unmultiplied(
                    icon_color[0],
                    icon_color[1],
                    icon_color[2],
                    icon_color[3],
                ),
            );
        } else if let Some(texture) = native_icon {
            ui.painter().image(
                texture.id(),
                icon_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else if let Some(texture) = svg_icons.get_icon_in(
            ui.ctx(),
            crate::domain::icon_area::IconArea::Folders,
            icon_name,
            render_size,
            icon_color,
        ) {
            ui.painter().image(
                texture.id(),
                icon_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }

        let title_x = icon_pos.x + icon_size + 6.0;

        let speaker_btn_size = 14.0;
        let has_speaker = media_owner_id == Some(tab.id) && is_playing;
        let speaker_width = if has_speaker {
            speaker_btn_size + 8.0
        } else {
            0.0
        };

        let title_max_width =
            ideal_tab_width - icon_size - close_btn_size - speaker_width - tab_padding * 2.0 - 12.0;

        let font_id = egui::FontId::proportional(13.0);
        let title_color = if is_active { text_color } else { inactive_text };

        // Translate special folder names (Desktop, Documents, etc.) for tab title
        let translated_title = display_title_for_tab_path(&tab.path, &tab.title, tag_definitions);
        let full_text = tab.appearance.title(&translated_title);
        if !tab.appearance.name.is_empty() && !is_item_dragging && drag_src.is_none() {
            let path = if is_active { live_path } else { &tab.path };
            response.clone().on_hover_text(
                if crate::domain::special_paths::is_virtual_path(path) {
                    translated_title.as_str()
                } else {
                    path
                },
            );
        }

        let galley =
            ui.painter()
                .layout_no_wrap(full_text.to_string(), font_id.clone(), title_color);

        let draw_pos = egui::pos2(title_x, content_rect.center().y);

        if galley.rect.width() > title_max_width {
            let mut boundaries: Vec<usize> = full_text.char_indices().map(|(i, _)| i).collect();
            boundaries.push(full_text.len());
            let mut low = 0usize;
            let mut high = boundaries.len().saturating_sub(1);

            while low < high {
                let mid = (low + high).div_ceil(2);
                let byte_idx = boundaries[mid];
                let mut test_text = String::with_capacity(byte_idx + 3);
                test_text.push_str(&full_text[..byte_idx]);
                test_text.push_str("...");
                let test_galley =
                    ui.painter()
                        .layout_no_wrap(test_text, font_id.clone(), title_color);

                if test_galley.rect.width() <= title_max_width {
                    low = mid;
                } else {
                    high = mid - 1;
                }
            }

            let title_text = if low > 0 {
                let keep_idx = boundaries[low];
                let mut out = String::with_capacity(keep_idx + 3);
                out.push_str(&full_text[..keep_idx]);
                out.push_str("...");
                out
            } else {
                "...".to_owned()
            };
            ui.painter().text(
                draw_pos,
                egui::Align2::LEFT_CENTER,
                title_text,
                font_id,
                title_color,
            );
        } else {
            // M-4: reuse already-computed galley — no re-layout inside painter.text()
            let paint_rect = egui::Align2::LEFT_CENTER.anchor_size(draw_pos, galley.size());
            ui.painter().galley(paint_rect.min, galley, title_color);
        }

        if has_speaker {
            let speaker_x = rect.max.x - close_btn_size - tab_padding - speaker_btn_size - 4.0;
            let speaker_y = content_rect.center().y - speaker_btn_size / 2.0;
            let speaker_rect = egui::Rect::from_min_size(
                egui::pos2(speaker_x, speaker_y),
                Vec2::splat(speaker_btn_size),
            );

            let speaker_response = ui.interact(
                speaker_rect,
                egui::Id::new(idx).with("speaker"), // M-8: no format! alloc
                egui::Sense::click(),
            );

            if speaker_response.clicked() {
                action = TabBarAction::ToggleMute(idx);
            }

            let icon_name = if is_muted { "vol_mute" } else { "vol_high" };
            let icon_color = if speaker_response.hovered() {
                if is_dark {
                    [255, 255, 255, 255]
                } else {
                    [0, 0, 0, 255]
                }
            } else if is_dark {
                [200, 200, 200, 255]
            } else {
                [80, 80, 80, 255]
            };

            if let Some(tex) = svg_icons.get_icon_in(
                ui.ctx(),
                crate::domain::icon_area::IconArea::Folders,
                icon_name,
                32,
                icon_color,
            ) {
                ui.painter().image(
                    tex.id(),
                    speaker_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }

            speaker_response.on_hover_text(if is_muted {
                rust_i18n::t!("tab_bar.unmute")
            } else {
                rust_i18n::t!("tab_bar.mute")
            });
        }

        let close_btn_x = rect.max.x - close_btn_size - tab_padding;
        let close_btn_y = content_rect.center().y - close_btn_size / 2.0;
        let close_btn_rect = egui::Rect::from_min_size(
            egui::pos2(close_btn_x, close_btn_y),
            Vec2::splat(close_btn_size),
        );

        let drag_started_on_control = press_origin.is_some_and(|origin| {
            close_btn_rect.contains(origin)
                || (has_speaker
                    && egui::Rect::from_min_size(
                        egui::pos2(
                            rect.max.x - close_btn_size - tab_padding - speaker_btn_size - 4.0,
                            content_rect.center().y - speaker_btn_size / 2.0,
                        ),
                        Vec2::splat(speaker_btn_size),
                    )
                    .contains(origin))
        });
        if !is_item_dragging
            && response.drag_started_by(egui::PointerButton::Primary)
            && !drag_started_on_control
        {
            ui.ctx().data_mut(|d| d.insert_temp(drag_id, idx));
            if idx != tab_manager.active_tab {
                action = TabBarAction::SwitchTab(idx);
            }
        }

        let close_response = super::context_menu::close_control(
            ui,
            close_btn_rect,
            egui::Id::new(idx).with("tab_close"),
            tab.pinned,
            backgrounds.hover,
            text_color,
            inactive_text,
        );

        if close_response.clicked() {
            action = if tab.pinned {
                TabBarAction::Context(idx, crate::tabs::TabAction::TogglePin)
            } else {
                TabBarAction::CloseTab(idx)
            };
        }
        if !is_item_dragging {
            use super::context_menu::{tab_context_menu, TabContextMenuOptions};
            use crate::tabs::actions::{close_candidates, TabAction};
            let context_response = if tab.pinned {
                response.union(close_response)
            } else {
                response
            };
            if let Some(command) = tab_context_menu(
                &context_response,
                TabContextMenuOptions {
                    pinned: tab.pinned,
                    can_duplicate: tab_manager.can_add_tab(),
                    can_close_left: !close_candidates(
                        &tab_manager.tabs,
                        idx,
                        TabAction::CloseLeft,
                        |t| t.pinned,
                    )
                    .is_empty(),
                    can_close_right: !close_candidates(
                        &tab_manager.tabs,
                        idx,
                        TabAction::CloseRight,
                        |t| t.pinned,
                    )
                    .is_empty(),
                    quick_access_action: crate::tabs::quick_access::tab_quick_access_action(
                        if is_active { live_path } else { &tab.path },
                        pinned_folders,
                    ),
                    tree_actions_available: tree_state.tree_actions_available(if is_active {
                        live_path
                    } else {
                        &tab.path
                    }),
                    can_reopen: Some(tab_manager.can_reopen_closed_tab()),
                    can_save_group: true,
                    auto_expand_tree,
                },
            ) {
                action = TabBarAction::Context(idx, command);
            }
        }
        preview.record(ui, rect, paint_start);
    }

    if let (Some(first), Some(last)) = (tab_rects.first(), tab_rects.last()) {
        let source = drag_src.filter(|_| !cancel_drag && source_owns_drag && !outside_release);
        preview.paint(
            ui,
            drag_id.with("preview"),
            source,
            first.union(*last).intersect(ui.clip_rect()),
        );
    }
    let drop_action = super::reorder::finish_drag(
        ui,
        drag_src,
        &tab_rects,
        cancel_drag || !source_owns_drag,
        pointer_pos,
        primary_released,
    );
    if !matches!(drop_action, TabBarAction::None) {
        action = drop_action;
    }

    action
}
