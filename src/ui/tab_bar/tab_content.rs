//! Location icon, title and optional controls shared by both main tab layouts.
use super::{appearance, tab_icon_style, MainTabs, Presentation, TabBackgrounds, TabBarAction};
use crate::domain::icon_area::IconArea;
use crate::domain::special_paths::{self, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::{icon_pack, theme};
use eframe::egui::{self, pos2, vec2, Color32, Rect, Vec2};
use rust_i18n::t;

const ICON: f32 = 16.0;
const PADDING: f32 = 8.0;

fn location_icon(
    ui: &egui::Ui,
    tabs: &mut MainTabs<'_>,
    path: &str,
    rect: Rect,
    selected: bool,
    tint: Color32,
) {
    let (name, color) = tab_icon_style(path, selected, tabs.tags);
    if name == "tag" {
        crate::ui::tag_icon::paint_filled(
            ui.painter(),
            rect.center(),
            ICON,
            Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3]),
        );
        return;
    }
    let area = IconArea::Folders;
    let texture = match path {
        COMPUTER_VIEW_ID => icon_pack::id_texture(
            ui.ctx(),
            area,
            icon_pack::IconId::Computer,
            crate::domain::file_entry::IconSize::Large,
        )
        .or_else(|| tabs.computer_icon.cloned()),
        RECYCLE_BIN_VIEW_ID => tabs.icon_loader.ensure_recycle_bin_icon(ui.ctx(), area),
        _ if special_paths::is_virtual_path(path) => None,
        _ => tabs
            .icon_loader
            .get_or_load_folder_navigation_icon(ui.ctx(), area, path),
    };
    let glyph = if special_paths::is_search_view_path(path) {
        "search"
    } else {
        name
    };
    let id = texture.as_ref().map(|icon| icon.id()).or_else(|| {
        tabs.svg_icons
            .get_icon_in(ui.ctx(), area, glyph, 32, tint.to_array())
            .map(|icon| icon.id())
    });
    if let Some(id) = id {
        ui.painter().image(
            id,
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

pub(super) fn label(ui: &egui::Ui, rect: Rect, title: &str, text: Color32) {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::simple_singleline(title.to_owned(), font, text);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width().max(0.0));
    let galley = ui.painter().layout_job(job);
    let pos = rect.left_center() - vec2(0.0, galley.size().y / 2.0);
    ui.painter().galley(pos, galley, text);
}

pub(super) fn mute_label(muted: bool) -> std::borrow::Cow<'static, str> {
    if muted {
        t!("tab_bar.unmute")
    } else {
        t!("tab_bar.mute")
    }
}

pub(super) struct Controls {
    pub close: Option<egui::Response>,
    pub speaker: Option<egui::Response>,
}

impl Controls {
    pub fn owns_press(&self, pos: egui::Pos2) -> bool {
        self.close
            .iter()
            .chain(&self.speaker)
            .any(|r| r.rect.contains(pos))
    }

    pub fn action(&self, index: usize, pinned: bool) -> Option<TabBarAction> {
        if self.close.as_ref().is_some_and(|r| r.clicked()) {
            return Some(if pinned {
                TabBarAction::Context(index, crate::tabs::TabAction::TogglePin)
            } else {
                TabBarAction::CloseTab(index)
            });
        }
        self.speaker
            .as_ref()
            .is_some_and(|r| r.clicked())
            .then_some(TabBarAction::ToggleMute(index))
    }
}

pub(super) fn paint(
    ui: &egui::Ui,
    tabs: &mut MainTabs<'_>,
    index: usize,
    mode: Presentation,
    response: &egui::Response,
    backgrounds: &TabBackgrounds,
    reordering: bool,
) -> Controls {
    let manager = tabs.manager;
    let tab = &manager.tabs[index];
    let active = index == manager.active_tab;
    let vertical = mode != Presentation::Horizontal;
    let compact = mode == Presentation::Compact;
    let rect = response.rect;
    let over = ui.rect_contains_pointer(rect);
    let drop_target = tabs.dragging_items && !active && over;
    let text = if vertical {
        super::vertical::paint_row(ui, response, active, drop_target)
    } else {
        backgrounds.paint(ui, rect, response, active, drop_target, tabs.dragging_items);
        if active {
            theme::text_color(ui.ctx())
        } else {
            theme::secondary_text_color(ui.ctx())
        }
    };
    appearance::paint_accent(ui, rect, tab.appearance.color);
    let path = if active {
        tabs.live_path
    } else {
        tab.path.as_str()
    };
    let automatic = appearance::display_title_for_tab_path(path, &tab.title, tabs.tags);
    let title = tab.appearance.title(&automatic);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            response.enabled(),
            active,
            title,
        )
    });
    let icon_x = if compact {
        rect.center().x
    } else {
        rect.left() + PADDING + ICON / 2.0
    };
    let icon = Rect::from_center_size(pos2(icon_x, rect.center().y), Vec2::splat(ICON));
    location_icon(ui, tabs, path, icon, active, text);

    let mut controls = Controls {
        close: None,
        speaker: None,
    };
    let playing = tabs.playing_tab == Some(tab.id);
    if compact {
        if tab.pinned {
            let center = rect.right_top() + vec2(-5.0, 6.0);
            if !icon_pack::paint_glyph(ui.painter(), icon_pack::IconId::Pin, center, 10.0, text) {
                SettingsIcon::Pin.paint_fallback(ui.painter(), center, 10.0, text);
            }
        }
        if playing {
            let speaker = if tabs.muted {
                SettingsIcon::VolumeMute
            } else {
                SettingsIcon::VolumeHigh
            };
            settings_ui::paint_icon(
                ui.painter(),
                speaker,
                rect.right_bottom() - vec2(5.0, 6.0),
                10.0,
                text,
            );
        }
    } else {
        let close_id = response.id.with("close");
        let close = Rect::from_center_size(
            rect.right_center() - vec2(PADDING + 8.0, 0.0),
            Vec2::splat(16.0),
        );
        let focused = ui.memory(|m| m.has_focus(close_id));
        if !vertical || tab.pinned || active || over || response.has_focus() || focused {
            let control = super::context_menu::close_control(
                ui,
                close,
                close_id,
                tab.pinned,
                backgrounds.hover,
                text,
                text,
            );
            control.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    control.enabled(),
                    if tab.pinned {
                        t!("tabs.unpin")
                    } else {
                        t!("tabs.close")
                    },
                )
            });
            if control.has_focus() {
                super::vertical::focus_ring(ui, close.expand(1.0));
            }
            controls.close = Some(control);
        }
        let mut end = close.left() - 5.0;
        if playing {
            let speaker =
                Rect::from_center_size(pos2(end - 7.0, rect.center().y), Vec2::splat(14.0));
            let button = ui.interact(speaker, response.id.with("speaker"), egui::Sense::click());
            if button.has_focus() {
                super::vertical::focus_ring(ui, speaker.expand(1.0));
            }
            button.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    button.enabled(),
                    mute_label(tabs.muted),
                )
            });
            let name = if tabs.muted { "vol_mute" } else { "vol_high" };
            let tint = if button.hovered() {
                theme::accent_color(ui.ctx())
            } else {
                text
            };
            if let Some(tex) =
                tabs.svg_icons
                    .get_icon_in(ui.ctx(), IconArea::Folders, name, 32, tint.to_array())
            {
                ui.painter().image(
                    tex.id(),
                    speaker,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            controls.speaker = Some(button.on_hover_text(mute_label(tabs.muted)));
            end = speaker.left() - 6.0;
        }
        label(
            ui,
            rect.with_min_x(icon.right() + 6.0).with_max_x(end),
            title,
            text,
        );
    }
    if !tabs.dragging_items
        && !reordering
        && (vertical || !tab.appearance.name.is_empty())
        && response.hovered()
    {
        let location = if special_paths::is_virtual_path(path) {
            automatic.as_str()
        } else {
            path
        };
        response.clone().on_hover_text(if title == location {
            title.to_owned()
        } else {
            format!("{title}\n{location}")
        });
    }
    controls
}
