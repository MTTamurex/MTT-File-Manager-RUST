//! Semantic icons of the settings window, drawn from the selected icon pack
//! (Buttons area) with a Remix Icon glyph for the Windows pack.

use super::style::{ICON_TILE_RADIUS, ICON_TILE_SIZE, ROW_ICON_SIZE};
use crate::domain::icon_area::IconArea;
use crate::ui::theme;
use crate::ui::video_overlay;
use eframe::egui::{self, emath::GuiRounding};

/// Declares the icons as (pack SVG name, Remix Icon glyph for the Windows pack).
macro_rules! settings_icons {
    ($($variant:ident => $name:literal, $glyph:literal;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum SettingsIcon {
            $($variant,)+
        }

        impl SettingsIcon {
            #[cfg(test)]
            pub(crate) const ALL: &[Self] = &[$(Self::$variant,)+];

            /// Name of the SVG in the embedded icon packs.
            pub(crate) fn pack_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }

            /// Remix Icon glyph drawn when the Buttons area uses the Windows pack.
            fn glyph(self) -> &'static str {
                match self {
                    $(Self::$variant => $glyph,)+
                }
            }
        }
    };
}

settings_icons! {
    Activity => "activity", "\u{eeab}"; // line-chart-line
    Application => "file_executable", "\u{ea44}"; // apps-line
    Archive => "compress", "\u{ea48}"; // archive-line
    Audio => "file_audio", "\u{ecf7}"; // file-music-line
    Calendar => "calendar", "\u{eb27}"; // calendar-line
    Back => "nav_back", "\u{ea64}"; // arrow-left-line
    Bookmark => "bookmark", "\u{eae5}"; // bookmark-line
    CheckCircle => "check_circle", "\u{eb81}"; // checkbox-circle-line
    ChevronLeft => "chevron_left", "\u{ea64}"; // arrow-left-s-line
    ChevronRight => "chevron_right", "\u{ea6e}"; // arrow-right-s-line
    Clock => "clock", "\u{f20f}"; // time-line
    Clipboard => "paste", "\u{eb91}"; // clipboard-line
    Close => "close", "\u{eb99}"; // close-line
    Code => "file_code", "\u{ecd1}"; // file-code-line
    Columns => "view_columns", "\u{ee8d}"; // layout-column-line
    Copy => "copy", "\u{ecd5}"; // file-copy-line
    Cpu => "cpu", "\u{ebf0}"; // cpu-line
    Crop => "crop", "\u{ec02}"; // crop-line
    Cut => "cut", "\u{f0c1}"; // scissors-cut-line
    Database => "database", "\u{ec16}"; // database-2-line
    Delete => "delete", "\u{ec2a}"; // delete-bin-line
    DiskAnalysis => "disk_analysis", "\u{eeab}"; // line-chart-line
    Display => "desktop", "\u{ebca}"; // computer-line
    Document => "file_document", "\u{ed0f}"; // file-text-line
    Drive => "drive", "\u{edf9}"; // hard-drive-2-line
    DualPanel => "dual_panel", "\u{ee8d}"; // layout-column-line
    Eraser => "eraser", "\u{ec9f}"; // eraser-line (no pack art yet)
    Export => "export_listing", "\u{ed15}"; // file-upload-line
    ExternalLink => "external-link", "\u{ecaf}"; // external-link-line
    Eye => "eye", "\u{ecb5}"; // eye-line
    File => "file", "\u{eceb}"; // file-line
    Fit => "maximize", "\u{ed9c}"; // fullscreen-line
    Folder => "folder", "\u{ed54}"; // folder-3-line
    FolderFilled => "folder_filled", "\u{ed61}"; // folder-fill
    FolderNew => "folder_new", "\u{ed5a}"; // folder-add-line
    FolderTransfer => "folder_transfer", "\u{ed7e}"; // folder-transfer-line (no pack art yet)
    Folders => "folders", "\u{ed8a}"; // folders-line
    Font => "file_font", "\u{ed8d}"; // font-size
    Forward => "nav_forward", "\u{ea6e}"; // arrow-right-line
    FullScreen => "maximize_2", "\u{f4d1}"; // expand-diagonal-line
    Grid => "view_grid", "\u{ee90}"; // layout-grid-line
    Grip => "grip", "\u{f38f}"; // draggable
    Home => "home", "\u{ee1d}"; // home-4-line
    Image => "image", "\u{ee4b}"; // image-line
    Info => "info", "\u{ee59}"; // information-line
    InvertSelection => "invert_selection", "\u{eb89}"; // checkbox-multiple-line
    Keyboard => "keyboard", "\u{ee73}"; // keyboard-box-line
    Languages => "languages", "\u{f226}"; // translate-2
    Layers => "group", "\u{f181}"; // stack-line
    List => "view_list", "\u{eebe}"; // list-unordered
    ListOrdered => "list_ordered", "\u{eebb}"; // list-ordered
    Lock => "lock", "\u{eece}"; // lock-line
    Message => "message", "\u{eb51}"; // chat-3-line
    Miller => "view_miller", "\u{ee8d}"; // layout-column-line
    Minimize => "minimize_2", "\u{ee4d}"; // inbox-archive-line
    Mouse => "mouse", "\u{ef7d}"; // mouse-line (shared glyph until packs provide this icon)
    Palette => "palette", "\u{efc5}"; // palette-line
    Pause => "pause", "\u{efd8}"; // pause-line
    Pin => "pin", "\u{f039}"; // pushpin-line
    Play => "play", "\u{f009}"; // play-circle-line
    RecycleBin => "recycle_bin", "\u{f05e}"; // recycle-line
    RotateLeft => "rotate_ccw", "\u{ea3c}"; // anticlockwise-line
    RotateRight => "rotate_cw", "\u{eb95}"; // clockwise-line
    Search => "search", "\u{f0d1}"; // search-line
    SearchComputer => "search_computer", "\u{f0d1}"; // search-line
    SelectAll => "select_all", "\u{eb89}"; // checkbox-multiple-line
    SelectNone => "select_none", "\u{eb87}"; // checkbox-multiple-blank-line
    Refresh => "refresh", "\u{f064}"; // refresh-line
    Rename => "rename", "\u{ec86}"; // edit-line
    Settings => "settings", "\u{f0ee}"; // settings-line
    Shelf => "shelf", "\u{ee4f}"; // inbox-line (no pack art yet)
    Sort => "sort", "\u{ea74}"; // arrow-up-down-line
    ShieldCheck => "shield_check", "\u{f100}"; // shield-check-line
    Sidebar => "sidebar_left_panel", "\u{ee94}"; // layout-left-line
    Sliders => "properties", "\u{ec9d}"; // equalizer-line
    Table => "view_details", "\u{f1de}"; // table-line
    Tabs => "tabs", "\u{f2c4}"; // window-2-line
    Tag => "tag", "\u{f023}"; // price-tag-3-line
    Terminal => "terminal", "\u{f1f6}"; // terminal-box-line
    TextWrap => "text_wrap", "\u{f200}"; // text-wrap
    Transfer => "transfer", "\u{ea62}"; // arrow-left-right-line
    Up => "nav_up", "\u{ea78}"; // arrow-up-line
    Video => "videos", "\u{f282}"; // video-line
    VolumeHigh => "vol_high", "\u{f2a2}"; // volume-up-line
    VolumeMute => "vol_mute", "\u{f29e}"; // volume-mute-line
    Warning => "warning", "\u{ea21}"; // alert-line
    Zap => "zap", "\u{ed3d}"; // flashlight-line
    ZoomIn => "zoom_in", "\u{f2db}"; // zoom-in-line
    ZoomOut => "zoom_out", "\u{f2dd}"; // zoom-out-line
}

/// Paints `icon` centred at `center`, `size` points wide.
pub fn paint_icon(
    painter: &egui::Painter,
    icon: SettingsIcon,
    center: egui::Pos2,
    size: f32,
    color: egui::Color32,
) {
    if crate::ui::icon_pack::paint_named(
        painter,
        IconArea::Buttons,
        icon.pack_name(),
        center,
        size,
        color,
    ) {
        return;
    }
    icon.paint_fallback(painter, center, size, color);
}

impl SettingsIcon {
    /// For callers that have already resolved the pack for their own icon area.
    pub(crate) fn paint_fallback(
        self,
        painter: &egui::Painter,
        center: egui::Pos2,
        size: f32,
        color: egui::Color32,
    ) {
        let font = egui::FontId::new(size, egui::FontFamily::Name("icons".into()));
        if self == Self::Close {
            // The font's line box leaves more space below the X at higher DPI.
            let mark = painter.layout_no_wrap(self.glyph().into(), font, color);
            if mark.mesh_bounds.is_positive() {
                let pos = center - mark.mesh_bounds.center().to_vec2();
                painter.galley(pos, mark, color);
            }
        } else {
            painter.text(
                center,
                egui::Align2::CENTER_CENTER,
                self.glyph(),
                font,
                color,
            );
        }
    }
}

/// Rounded square with a tinted icon, shown at the start of a setting row.
pub fn icon_tile(ui: &mut egui::Ui, icon: SettingsIcon) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(ICON_TILE_SIZE), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let colors = theme::settings_colors(ui.ctx());
    ui.painter()
        .rect_filled(rect, ICON_TILE_RADIUS, colors.icon_tile);
    paint_icon(
        ui.painter(),
        icon,
        rect.center(),
        ROW_ICON_SIZE,
        colors.icon,
    );
}

/// Icon-only button; `label` is its tooltip and accessible name.
pub fn icon_button(ui: &mut egui::Ui, icon: SettingsIcon, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(28.0), egui::Sense::click());
    icon.show_button(ui, rect, response, label)
}

impl SettingsIcon {
    /// Present an already allocated button, including its tooltip and accessible name.
    pub(in crate::ui::components) fn show_button(
        self,
        ui: &egui::Ui,
        rect: egui::Rect,
        response: egui::Response,
        label: &str,
    ) -> egui::Response {
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label);
        if ui.is_rect_visible(rect) {
            let rect = if self == Self::Close {
                rect.round_to_pixels(ui.painter().pixels_per_point())
            } else {
                rect
            };
            let colors = theme::settings_colors(ui.ctx());
            let focused = response.has_focus();
            let color = if response.hovered() || focused {
                ui.painter().rect_filled(rect, 6.0, colors.control_hover);
                colors.accent
            } else {
                colors.secondary
            };
            paint_icon(ui.painter(), self, rect.center(), 18.0, color);
            if focused {
                super::paint_focus_outline(ui, rect, 6.0);
            }
        }
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
        });
        response
    }
}

/// Square on/off button showing only `icon`; `label` is its tooltip and
/// accessible name. The selected state has a tinted surface and an outline.
pub fn icon_toggle_button(
    ui: &mut egui::Ui,
    icon: SettingsIcon,
    selected: bool,
    label: &str,
) -> egui::Response {
    icon_toggle_button_sized(ui, icon, selected, label, 26.0)
}

pub(crate) fn icon_toggle_button_sized(
    ui: &mut egui::Ui,
    icon: SettingsIcon,
    selected: bool,
    label: &str,
    size: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    video_overlay::hover_text(&response, label);
    if ui.is_rect_visible(rect) {
        let colors = theme::settings_colors(ui.ctx());
        let active = response.hovered() || response.has_focus();
        if selected {
            ui.painter().rect(
                rect,
                6.0,
                super::accent_tint(ui.ctx()),
                egui::Stroke::new(1.0, colors.accent),
                egui::StrokeKind::Inside,
            );
        } else if active {
            ui.painter().rect_filled(rect, 6.0, colors.control_hover);
        }
        let color = if selected || active {
            colors.accent
        } else {
            colors.secondary
        };
        paint_icon(ui.painter(), icon, rect.center(), 16.0, color);
        if response.has_focus() && !selected {
            super::paint_focus_outline(ui, rect, 6.0);
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), selected, label)
    });
    response
}

/// Context whose fonts include the "icons" family that the app registers at startup.
#[cfg(test)]
pub(crate) fn context_with_icon_font() -> egui::Context {
    let ctx = egui::Context::default();
    let mut fonts = egui::FontDefinitions::default();
    fonts.families.insert(
        egui::FontFamily::Name("icons".into()),
        fonts.families[&egui::FontFamily::Proportional].clone(),
    );
    ctx.set_fonts(fonts);
    ctx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pack_backed_settings_icon_exists_in_the_packs() {
        let names = crate::embedded_assets::icon_packs::NAMES;
        for &icon in SettingsIcon::ALL {
            // These draw the Remix glyph until the packs provide them.
            if matches!(
                icon,
                SettingsIcon::Mouse
                    | SettingsIcon::Shelf
                    | SettingsIcon::Eraser
                    | SettingsIcon::FolderTransfer
            ) {
                continue;
            }
            assert!(names.contains(&icon.pack_name()), "{icon:?}");
        }
    }

    #[test]
    fn toggle_tooltip_registers_its_overlap_with_native_video() {
        let ctx = context_with_icon_font();
        ctx.global_style_mut(|style| {
            style.animation_time = 0.0;
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 300.0));
        let mut button_rect = egui::Rect::NOTHING;
        let mut video_rect = egui::Rect::NOTHING;
        let mut overlays = Vec::new();
        for frame in 0..6 {
            let events = if frame == 0 {
                Vec::new()
            } else {
                vec![egui::Event::PointerMoved(button_rect.center())]
            };
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(f64::from(frame)),
                    events,
                    ..Default::default()
                },
                |ui| {
                    video_overlay::begin_frame(&ctx);
                    video_overlay::set_video_rect(ui, video_rect);
                    button_rect =
                        icon_toggle_button(ui, SettingsIcon::Table, false, "Compact rows").rect;
                    overlays = video_overlay::current_rects(&ctx, None, None);
                },
            );
            video_rect = egui::Rect::from_min_max(
                egui::pos2(screen.left(), button_rect.bottom()),
                screen.max,
            );
        }
        assert_eq!(overlays.len(), 1);
        assert!(overlays[0].rect.intersect(video_rect).is_positive());
    }
}
