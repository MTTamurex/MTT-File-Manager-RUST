//! Widths in egui points, after reserving any window controls on this row.
use super::super::DETAILS_WIDTH;
use super::popup::Page;
use crate::app::shortcuts::ShortcutBindings;
use crate::ui::{
    svg_icons::SvgIconManager,
    theme,
    toolbar::{
        layout_buttons::{self, LayoutButtons},
        ToolbarAction, ToolbarLayout,
    },
};
use eframe::egui::{self, Rect, Ui};
use std::sync::Arc;

const SIDEBAR: f32 = 32.0;
const NAV_BUTTON: f32 = theme::ICON_SIZE_MD + 2.0 * theme::PADDING_SM;
const ICON_MENU: f32 = 38.0;
const QUICK: f32 = DETAILS_WIDTH;
pub(super) const DIVIDER: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Menus {
    Labels([f32; 3]),
    Icons,
    More,
    Hidden,
}

impl Menus {
    pub fn widths(self) -> [f32; 3] {
        match self {
            Self::Labels(widths) => widths,
            Self::Icons => [ICON_MENU; 3],
            Self::More => [QUICK, 0.0, 0.0],
            Self::Hidden => [0.0; 3],
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub fields: egui::Rect,
    pub commands: egui::Rect,
    pub menus: Menus,
    pub gap: f32,
    pub quick: bool,
    pub navigation: bool,
    pub hidden: bool,
    search_width: f32,
}

impl Layout {
    pub fn fit(row: egui::Rect, labels: [f32; 3], hidden: bool) -> Self {
        let labeled = Menus::Labels(labels.map(|w| ICON_MENU + 6.0 + w.ceil()));
        let target = (row.width() * 0.21).clamp(180.0, 240.0);
        // Leave Lock and Details in fixed, directly accessible slots. At the
        // smallest scale-adjusted widths More also takes the navigation items.
        for (menus, gap, quick, navigation, min_address, min_search) in [
            (labeled, 6.0, true, true, 144.0, 128.0),
            (labeled, 2.0, true, true, 124.0, 120.0),
            (Menus::Icons, 2.0, true, true, 82.0, 108.0),
            (Menus::More, 2.0, true, true, 100.0, 108.0),
            (Menus::More, 2.0, false, true, 88.0, 104.0),
            (Menus::More, 2.0, false, false, 88.0, 86.0),
        ] {
            let menus = if hidden && navigation {
                Menus::Hidden
            } else {
                menus
            };
            let menu_width = match menus {
                Menus::Hidden => 0.0,
                Menus::More => QUICK + gap,
                _ => menus.widths().iter().sum::<f32>() + 4.0 * gap + DIVIDER,
            };
            let count = if hidden {
                1.0
            } else if quick {
                4.0
            } else {
                2.0
            };
            let width = menu_width + count * QUICK + (count - 1.0) * gap;
            let commands = row.with_min_x(row.right() - width);
            let fields = row
                .with_min_x(row.left() + SIDEBAR + gap)
                .with_max_x(commands.left() - gap);
            let nav = if navigation {
                4.0 * (NAV_BUTTON + gap)
            } else {
                0.0
            };
            let room = fields.width() - nav - gap;
            if navigation && room < min_address + min_search {
                continue;
            }
            // The address absorbs resizing until it reaches its preferred
            // minimum. Only then does search give up space.
            let search_width = (room - min_address).clamp(min_search, target);
            return Self {
                fields,
                commands,
                menus,
                gap,
                quick,
                navigation,
                hidden,
                search_width,
            };
        }
        unreachable!("the last layout always fits the minimum window size")
    }

    pub fn toolbar(self) -> ToolbarLayout {
        ToolbarLayout::Integrated {
            navigation: self.navigation,
            gap: self.gap,
            search_width: self.search_width,
        }
    }
}

pub(super) fn row(ui: &mut Ui, id: &str, rect: Rect) -> Ui {
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.shrink_clip_rect(rect);
    row
}

/// Lay out the fields and both ends of the caption without borrowing the file pane.
pub(in crate::ui) struct Caption {
    pub(super) commands: Ui,
    pub(super) layout: Layout,
    pub(super) labels: Option<[Arc<egui::Galley>; 3]>,
    fields: Ui,
    action: Option<ToolbarAction>,
}

impl Caption {
    pub fn new(
        ui: &mut Ui,
        icons: &mut SvgIconManager,
        shortcuts: &ShortcutBindings,
        buttons: LayoutButtons,
        hidden: bool,
    ) -> Self {
        let rect = ui.max_rect();
        let labels = (!hidden).then(|| {
            let font = egui::TextStyle::Button.resolve(ui.style());
            let color = theme::text_color(ui.ctx());
            Page::MAIN.map(|page| {
                ui.painter()
                    .layout_no_wrap(page.label().into_owned(), font.clone(), color)
            })
        });
        let widths = labels.as_ref().map_or([0.0; 3], |labels| {
            labels.each_ref().map(|text| text.size().x)
        });
        let layout = Layout::fit(rect, widths, hidden);
        let mut sidebar = row(ui, "caption_sidebar", rect.with_max_x(layout.fields.left()));
        let mut action =
            layout_buttons::sidebar_button(&mut sidebar, icons, buttons.sidebar_mode, shortcuts)
                .clicked()
                .then_some(ToolbarAction::CycleSidebarMode);
        if hidden {
            let mut end = row(ui, "caption_dual", rect.with_min_x(rect.right() - QUICK));
            if layout_buttons::dual_panel_button(&mut end, icons, buttons.dual_panel, shortcuts)
                .clicked()
            {
                action = Some(ToolbarAction::ToggleDualPanel);
            }
        }
        let mut commands = row(ui, "caption_buttons", layout.commands);
        commands.spacing_mut().item_spacing.x = layout.gap;
        let mut fields = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("caption_fields")
                .max_rect(layout.fields),
        );
        fields.shrink_clip_rect(layout.fields);
        // With horizontal tabs this row does not inherit the caption's height.
        fields.spacing_mut().interact_size.y = layout.fields.height();
        Self {
            commands,
            layout,
            labels,
            fields,
            action,
        }
    }

    pub fn into_fields(self) -> (Ui, ToolbarLayout, Option<ToolbarAction>) {
        (self.fields, self.layout.toolbar(), self.action)
    }
}

#[test]
fn commands_keep_the_fields_usable_across_all_layout_transitions() {
    for labels in [[38., 23., 28.], [110., 120., 100.]] {
        for hidden in [true, false] {
            for width in 276..=2100 {
                let rect = Rect::from_min_size(egui::pos2(8., 7.), egui::vec2(width as f32, 32.));
                let layout = Layout::fit(rect, labels, hidden);
                let nav_width = if layout.navigation {
                    4.0 * (NAV_BUTTON + layout.gap)
                } else {
                    0.0
                };
                let address = layout.fields.width() - nav_width - layout.search_width - layout.gap;
                assert!(address >= 64., "width: {width}, address: {address}");
                assert!((86.0..=240.0).contains(&layout.search_width));
                assert!(layout.fields.right() < layout.commands.left());
                assert_eq!(layout.commands.right(), rect.right());
                if !layout.navigation || !layout.quick && !hidden {
                    assert_eq!(layout.menus, Menus::More);
                }
                if width > 1200 {
                    assert_eq!(layout.search_width, 240.);
                    assert!(matches!(layout.menus, Menus::Labels(_) | Menus::Hidden));
                }
            }
        }
    }
}
