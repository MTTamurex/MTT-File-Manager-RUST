//! Item slot rendering for grid view.
//!
//! This module contains the rendering logic for individual items in grid view.

use crate::domain::file_entry::{FileEntry, SyncStatus};
use crate::domain::file_tag::FileTag;
// PERFORMANCE: Use FxHashSet for PathBuf keys - faster hashing
use crate::ui::cache::FxHashSet;
use crate::ui::icon_loader::IconLoader;
use eframe::egui;
use rustc_hash::FxHashMap;

pub(crate) mod badges;
mod captions;
mod drive_slot;
mod file_slot;
mod folder_slot;
pub(crate) mod layout;
pub(crate) mod media_badge;

pub(crate) use drive_slot::{drive_card_size, CARD_RADIUS as DRIVE_CARD_RADIUS};
use drive_slot::{render_drive_slot, render_location_card};
use file_slot::render_file_slot;
pub(crate) use file_slot::thumbnail_request_limit;
use folder_slot::render_directory_slot;

use std::borrow::Cow;

/// Returns a translated display name for special folders (OneDrive Desktop, Documents, etc.),
/// or the original filesystem name if not a special folder.
pub(crate) fn display_name_for_item(item: &FileEntry) -> Cow<'_, str> {
    if item.is_dir {
        if let Some(translated) =
            crate::infrastructure::onedrive::special_folder_display_name(&item.path)
        {
            return Cow::Owned(translated);
        }
    }
    Cow::Borrowed(&item.name)
}

/// Trait for operations needed to render an item slot
pub trait ItemSlotOperations {
    /// Requests thumbnail loading
    /// `modified`: file modification time (seconds since epoch) from folder enumeration.
    /// Pass 0 if unknown (worker will fall back to metadata syscall).
    fn request_thumbnail_load(
        &mut self,
        path: std::path::PathBuf,
        size: u32,
        directory_index: Option<usize>,
        modified: u64,
    );
    /// Requests folder scan
    fn request_folder_scan(&mut self, path: std::path::PathBuf);
    /// Requests native folder preview loading (sandwich effect)
    fn request_folder_preview_load(&mut self, path: std::path::PathBuf, size_px: u32);
    /// Requests async icon loading (e.g.: .exe)
    fn request_icon_load(&mut self, path: std::path::PathBuf);
    /// Executes rename
    fn rename_item(&mut self, idx: usize);
}

/// Context for item slot rendering
pub struct ItemSlotContext<'a> {
    /// The item to be rendered
    pub item: &'a FileEntry,
    /// Item index in the list
    pub idx: usize,
    pub(crate) layout: layout::GridLayout,
    pub(crate) size_label: Option<&'a str>,
    /// Visual scale applied to the thumbnail or icon without changing layout.
    pub hover_scale: f32,
    /// Whether renaming is active
    pub is_renaming: bool,
    /// Rename text (if applicable)
    pub renaming_text: Option<&'a mut String>,
    /// Whether to focus the rename input
    pub focus_rename: bool,
    /// Name label bounds used for click-to-rename hit testing in grid view.
    pub rename_name_rect: Option<egui::Rect>,
    /// Whether in Recycle Bin view (avoids heavy IO and thumbnails)
    pub is_recycle_bin_view: bool,
    /// Whether the slot is shown in This PC (saved UNC destinations use a network icon).
    pub is_computer_view: bool,
    /// Cache de texturas (LRU)
    pub texture_cache: &'a mut lru::LruCache<std::path::PathBuf, egui::TextureHandle>,
    /// Bucket sizes most recently requested for each path. Used to decide
    /// re-extraction need without comparing against actual texture dims
    /// (which loops forever for naturally-small source images).
    pub attempted_thumbnail_bucket: &'a lru::LruCache<std::path::PathBuf, u32>,
    /// Icon loader (PERSISTENT - do not create a new one each call!)
    pub icon_loader: &'a mut IconLoader,
    /// Set of scanned folders
    pub scanned_folders: &'a mut lru::LruCache<std::path::PathBuf, ()>,
    /// Set of items loading (file thumbnails)
    pub loading_set: &'a mut crate::ui::cache::ThumbnailLoads,
    /// Set of items loading icons (e.g.: .exe)
    pub loading_icons: &'a mut crate::ui::icon_loader::IconLoadTracker,
    /// Set of icons that failed (prevents infinite retry)
    pub failed_icons: &'a crate::ui::icon_loader::IconFailureTracker,
    /// Folder preview cache (Native Sandwich)
    pub folder_preview_cache: &'a mut crate::ui::cache::FolderPreviewCache,
    /// Set of folders loading native preview
    pub folder_preview_loading: &'a mut FxHashSet<std::path::PathBuf>,
    /// Skip media discovery/cover scan for folder previews in special directories.
    pub skip_folder_media_reads: bool,
    /// Paths that failed thumbnail generation (LRU bounded)
    pub failed_thumbnails: &'a lru::LruCache<std::path::PathBuf, ()>,
    /// Set of items awaiting GPU upload
    pub pending_upload_set: &'a mut FxHashSet<std::path::PathBuf>,
    pub is_dense_mode: bool,
    pub is_scrolling: bool,
    /// The hover card needs the regular icon even if the slot shows a thumbnail.
    pub icon_for_tooltip: bool,
    /// Use a lower thumbnail bucket while scrolling. Intended for OpenGL,
    /// where texture uploads block the UI thread more aggressively.
    pub low_res_thumbnails_while_scrolling: bool,
    /// Use a lower folder-preview bucket and request cap while scrolling.
    pub low_res_folder_previews_while_scrolling: bool,
    /// Whether this slot may enqueue thumbnail work. Grid overscan rows are
    /// rendered for smooth scrolling, but visible slots must get request
    /// budget first to avoid top-left pop-in after cache flush/restore.
    pub allow_thumbnail_requests: bool,
    /// Per-frame cap to prevent burst of thumbnail requests on folder entry
    pub thumbnail_requests_this_frame: &'a mut usize,
    /// Per-frame cap for heavier folder preview requests
    pub folder_preview_requests_this_frame: &'a mut usize,
    /// Tag IDs assigned to this item, if any.
    pub item_tag_ids: Option<&'a [i64]>,
    /// Tag definitions for color lookup.
    pub tag_definitions: &'a FxHashMap<i64, FileTag>,
    /// Output: what the slot drew, read by the item's hover card.
    pub drawn: SlotVisual,
}

/// What a slot drew for its item, so the hover card neither repeats a
/// thumbnail that is already on screen nor looks the icon up again.
#[derive(Default)]
pub struct SlotVisual {
    /// The item's regular icon (never its thumbnail or folder preview).
    pub icon: Option<egui::TextureHandle>,
    /// Whether the slot shows the item's thumbnail instead of its icon.
    pub shows_thumbnail: bool,
}

fn scaled_visual_rect(rect: egui::Rect, scale: f32) -> egui::Rect {
    egui::Rect::from_center_size(rect.center(), rect.size() * scale)
}

/// Renders an item slot for grid view
pub fn render_item_slot<O: ItemSlotOperations>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    ctx: &mut ItemSlotContext,
    ops: &mut O,
) {
    if let Some(drive_info) = &ctx.item.drive_info {
        render_drive_slot(ui, rect, ctx, ops, drive_info);
        return;
    } else if ctx.is_computer_view {
        render_location_card(ui, rect, ctx, ops);
        return;
    } else if ctx.item.is_dir && !ctx.item.is_archive() {
        render_directory_slot(ui, rect, ctx, ops);
    } else {
        render_file_slot(ui, rect, ctx, ops);
    }
    if let Some(name) = ctx.rename_name_rect {
        captions::render(
            ui,
            ctx.item,
            ctx.layout,
            name,
            ctx.is_renaming,
            ctx.size_label,
        );
    }
}
