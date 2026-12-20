//! Hover preview card: the tooltip shown over files, folders and drives in the
//! list, grid and search views.
//!
//! Callers describe the item with a [`HoverCard`] and show it with [`show`].
//! One card has a header (icon, name, type and size), an optional thumbnail,
//! metadata rows and tag chips; empty areas are left out entirely.

mod entry;
mod header;
mod metadata;
mod thumbnail;

pub(crate) use entry::{cached_media_thumbnail, entry_card, EntryCardInput};
pub(crate) use metadata::{MetaIcon, MetaRow};
pub(crate) use tag_chips::resolve as resolve_tags;
pub(crate) use thumbnail::tooltip_thumbnail;

use crate::domain::file_entry::DriveInfo;
use crate::domain::file_tag::FileTag;
use crate::infrastructure::windows::format_size;
use crate::ui::components::settings_ui::SettingsIcon;
use crate::ui::components::tag_chips;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;
use std::borrow::Cow;

/// Card width without a thumbnail.
const COMPACT_WIDTH: f32 = 300.0;
/// Card width when a thumbnail is shown.
const MEDIA_WIDTH: f32 = 360.0;
/// Inner padding of the card surface.
const PADDING: i8 = 12;
/// Space between the card's groups (header, thumbnail, metadata, tags).
const GROUP_SPACING: f32 = 10.0;

/// Everything one hover card shows. Optional parts are omitted when empty.
pub(crate) struct HoverCard<'a> {
    pub name: Cow<'a, str>,
    /// Icon the item already uses in the view; a semantic glyph replaces it
    /// while it is not loaded.
    pub icon: Option<&'a egui::TextureHandle>,
    pub fallback_icon: SettingsIcon,
    /// Type label, e.g. "WEBM File".
    pub kind: String,
    /// Formatted size; `None` hides it (folders, unknown sizes).
    pub size: Option<String>,
    /// Thumbnail to show; already filtered by [`tooltip_thumbnail`].
    pub thumbnail: Option<&'a egui::TextureHandle>,
    /// Folder that holds the item.
    pub location: Option<String>,
    pub rows: Vec<MetaRow>,
    /// Tags assigned to the item, in assignment order.
    pub tags: Vec<&'a FileTag>,
}

/// Shows `card` at the pointer as the tooltip of the widget `owner`.
pub(crate) fn show(ui: &egui::Ui, owner: egui::Id, card: &HoverCard) {
    let Some(mouse_pos) = ui.input(|input| input.pointer.hover_pos()) else {
        return;
    };
    let tooltip_id = owner.with("tooltip");
    let tooltip_layer = egui::LayerId::new(egui::Order::Tooltip, tooltip_id);
    let width = if card.thumbnail.is_some() {
        MEDIA_WIDTH
    } else {
        COMPACT_WIDTH
    };
    let response = crate::ui::video_overlay::without_shadow_if_needed(ui.ctx(), tooltip_id, || {
        let mut tooltip =
            egui::Tooltip::always_open(ui.ctx().clone(), tooltip_layer, owner, mouse_pos);
        tooltip.popup = tooltip.popup.frame(card_frame(ui.ctx())).width(width);
        tooltip.show(|ui| {
            ui.set_width(width - f32::from(PADDING) * 2.0);
            body(ui, card);
        })
    });
    if let Some(response) = response {
        crate::ui::video_overlay::register_rect(ui.ctx(), tooltip_id, response.response.rect);
    }
}

/// Popup frame with the card surface and border of the redesigned windows.
fn card_frame(ctx: &egui::Context) -> egui::Frame {
    let colors = theme::settings_colors(ctx);
    egui::Frame::popup(&ctx.global_style())
        .inner_margin(egui::Margin::same(PADDING))
        .fill(colors.card)
        .stroke(egui::Stroke::new(1.0, colors.card_border))
}

fn body(ui: &mut egui::Ui, card: &HoverCard) {
    ui.spacing_mut().item_spacing = egui::vec2(6.0, 0.0);
    header::render(ui, card);
    if let Some(texture) = card.thumbnail {
        ui.add_space(GROUP_SPACING);
        thumbnail::render(ui, texture);
    }
    let has_metadata = card.location.is_some() || !card.rows.is_empty();
    if has_metadata {
        separator(ui);
        if let Some(location) = &card.location {
            metadata::location(ui, location);
        }
        for row in &card.rows {
            metadata::row(ui, row);
        }
    }
    if !card.tags.is_empty() {
        separator(ui);
        tag_chips::render(ui, &card.tags);
    }
}

/// Thin divider between two groups of the card.
fn separator(ui: &mut egui::Ui) {
    ui.add_space(GROUP_SPACING);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, 0.0, theme::settings_colors(ui.ctx()).separator);
    ui.add_space(GROUP_SPACING - 2.0);
}

/// Hover card of a drive: its type in the header, space and file system below.
pub(crate) fn drive_card<'a>(
    name: Cow<'a, str>,
    drive: &DriveInfo,
    icon: Option<&'a egui::TextureHandle>,
) -> HoverCard<'a> {
    let file_system = if drive.file_system.is_empty() {
        "NTFS".to_string()
    } else {
        drive.file_system.clone()
    };
    let used_space = drive.total_space.saturating_sub(drive.free_space);
    HoverCard {
        name,
        icon,
        fallback_icon: SettingsIcon::Drive,
        kind: format!("{:?}", drive.drive_type),
        size: None,
        thumbnail: None,
        location: None,
        rows: vec![
            MetaRow::new(None, &t!("file_info.used_space"), format_size(used_space)),
            MetaRow::new(
                None,
                &t!("file_info.free_space"),
                format_size(drive.free_space),
            ),
            MetaRow::new(
                None,
                &t!("file_info.total_space"),
                format_size(drive.total_space),
            ),
            MetaRow::new(None, &t!("file_info.filesystem"), file_system),
        ],
        tags: Vec::new(),
    }
}
