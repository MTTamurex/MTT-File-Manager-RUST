use crate::app::navigation_state::ThemeMode;
use eframe::egui::{Color32, Context, Stroke, Visuals};

pub fn background(ctx: &Context, legacy: Color32) -> Color32 {
    super::current_palette(ctx).map_or(legacy, |p| p.background)
}

pub fn surface(ctx: &Context, legacy: Color32) -> Color32 {
    super::current_palette(ctx).map_or(legacy, |p| p.surface)
}

pub fn raised(ctx: &Context, legacy: Color32) -> Color32 {
    super::current_palette(ctx).map_or(legacy, |p| p.raised)
}

pub fn hover(ctx: &Context, legacy: Color32) -> Color32 {
    super::current_palette(ctx).map_or(legacy, |p| p.hover)
}

pub fn border(ctx: &Context, legacy: Color32) -> Color32 {
    super::current_palette(ctx).map_or(legacy, |p| p.border)
}

pub fn tab_strip(ctx: &Context, legacy: Color32) -> Color32 {
    super::current_palette(ctx).map_or(legacy, |p| p.tab_strip)
}

pub fn panel(ctx: &Context, legacy: Color32) -> Color32 {
    super::current_palette(ctx).map_or(legacy, |p| p.panel)
}

pub fn text(ctx: &Context, legacy: Color32) -> Color32 {
    super::current_palette(ctx).map_or(legacy, |p| p.text)
}

pub fn secondary(ctx: &Context, legacy: Color32) -> Color32 {
    super::current_palette(ctx).map_or(legacy, |p| p.secondary)
}

/// Semantic colors shared by the file manager and standalone viewer chrome.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// File area and egui panel fill.
    pub background: Color32,
    /// Navigation sidebar, details panel, toolbars and the active tab.
    pub surface: Color32,
    /// Strip behind the tabs, inactive tabs and the native caption.
    pub tab_strip: Color32,
    /// Popups and dialogs; in light palettes, also the details panel tiles.
    pub panel: Color32,
    pub input: Color32,
    pub raised: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub border: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub accent: Color32,
    pub selection: Color32,
    pub selection_text: Color32,
}

pub fn for_mode(mode: ThemeMode) -> Option<Palette> {
    match mode {
        ThemeMode::DarkDeep => Some(Palette {
            background: Color32::from_gray(24),
            surface: Color32::from_gray(30),
            tab_strip: Color32::from_gray(24),
            panel: Color32::from_gray(30),
            input: Color32::from_gray(20),
            raised: Color32::from_gray(37),
            hover: Color32::from_gray(44),
            active: Color32::from_gray(54),
            border: Color32::from_gray(64),
            text: Color32::from_gray(230),
            secondary: Color32::from_gray(170),
            accent: Color32::from_rgb(96, 173, 255),
            selection: Color32::from_rgb(35, 62, 94),
            selection_text: Color32::from_rgb(225, 237, 255),
        }),
        ThemeMode::GitHubDark => Some(Palette {
            background: Color32::from_rgb(13, 17, 23),
            surface: Color32::from_rgb(22, 27, 34),
            tab_strip: Color32::from_rgb(13, 17, 23),
            panel: Color32::from_rgb(22, 27, 34),
            input: Color32::from_rgb(13, 17, 23),
            raised: Color32::from_rgb(33, 38, 45),
            hover: Color32::from_rgb(41, 46, 54),
            active: Color32::from_rgb(48, 54, 61),
            border: Color32::from_rgb(48, 54, 61),
            text: Color32::from_rgb(230, 237, 243),
            secondary: Color32::from_rgb(157, 167, 179),
            accent: Color32::from_rgb(88, 166, 255),
            selection: Color32::from_rgb(31, 58, 96),
            selection_text: Color32::from_rgb(230, 237, 243),
        }),
        ThemeMode::SoftGraphite => Some(Palette {
            background: Color32::from_rgb(0xF8, 0xF9, 0xFA),
            surface: Color32::from_rgb(0xEA, 0xEC, 0xEF),
            tab_strip: Color32::from_rgb(0xF1, 0xF2, 0xF4),
            panel: Color32::from_rgb(0xFC, 0xFC, 0xFD),
            input: Color32::WHITE,
            raised: Color32::from_rgb(0xE4, 0xE7, 0xEB),
            hover: Color32::from_rgb(0xDD, 0xE1, 0xE6),
            active: Color32::from_rgb(0xD0, 0xD5, 0xDC),
            border: Color32::from_rgb(0xD6, 0xD9, 0xDF),
            text: Color32::from_rgb(0x1F, 0x23, 0x28),
            secondary: Color32::from_rgb(0x4F, 0x58, 0x62),
            accent: Color32::from_rgb(0x59, 0x6D, 0x86),
            selection: Color32::from_rgb(0xC8, 0xD1, 0xDC),
            selection_text: Color32::from_rgb(0x1F, 0x23, 0x28),
        }),
        ThemeMode::WarmIvory => Some(Palette {
            background: Color32::from_rgb(0xFA, 0xF8, 0xF4),
            surface: Color32::from_rgb(0xEE, 0xE9, 0xE1),
            tab_strip: Color32::from_rgb(0xF4, 0xF0, 0xEA),
            panel: Color32::from_rgb(0xFF, 0xFC, 0xF8),
            input: Color32::WHITE,
            raised: Color32::from_rgb(0xE9, 0xE3, 0xD9),
            hover: Color32::from_rgb(0xE3, 0xDC, 0xD0),
            active: Color32::from_rgb(0xD6, 0xCD, 0xBF),
            border: Color32::from_rgb(0xDC, 0xD5, 0xCA),
            text: Color32::from_rgb(0x2B, 0x26, 0x20),
            secondary: Color32::from_rgb(0x5A, 0x51, 0x45),
            accent: Color32::from_rgb(0xA1, 0x7A, 0x4C),
            selection: Color32::from_rgb(0xDB, 0xCC, 0xBA),
            selection_text: Color32::from_rgb(0x2B, 0x26, 0x20),
        }),
        _ => None,
    }
}

impl Palette {
    pub fn apply(self, visuals: &mut Visuals) {
        visuals.window_fill = self.panel;
        visuals.panel_fill = self.background;
        visuals.extreme_bg_color = self.input;
        visuals.faint_bg_color = self.surface;
        visuals.code_bg_color = self.surface;
        visuals.window_stroke = Stroke::new(1.0, self.border);
        visuals.override_text_color = Some(self.text);
        visuals.weak_text_color = Some(self.secondary);
        visuals.hyperlink_color = self.accent;
        visuals.selection.bg_fill = self.selection;
        visuals.selection.stroke = Stroke::new(1.0, self.selection_text);

        let widgets = &mut visuals.widgets;
        widgets.noninteractive.bg_fill = self.surface;
        widgets.noninteractive.weak_bg_fill = self.surface;
        widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        for (widget, fill) in [
            (&mut widgets.inactive, self.raised),
            (&mut widgets.hovered, self.hover),
            (&mut widgets.active, self.active),
            (&mut widgets.open, self.raised),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::new(1.0, self.border);
            widget.fg_stroke = Stroke::new(1.0, self.text);
        }
    }
}
