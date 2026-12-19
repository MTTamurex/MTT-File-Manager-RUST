pub mod actions;
mod background;
mod content_preview;
mod details;
pub mod image_preview;
pub(crate) mod inspector;
mod item_icon;
pub(crate) mod markdown_preview;
pub(crate) mod markdown_safety;
mod pdf_preview;
mod svg_preview;
mod text_preview;
pub(crate) mod text_syntax;
pub(crate) mod ts_preview;
pub mod utils;
pub mod video_preview;
mod visual;

use crate::domain::file_entry::FileEntry;
use crate::infrastructure::windows::MediaMetadata;
use crate::ui::components::settings_ui::SettingsIcon;
use crate::ui::components::MediaPreview;
use crate::ui::icon_loader::IconLoader;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;
use inspector::folder::FolderSize;
use inspector::header::{self, Button, Header};
use inspector::section::Blocks;
use inspector::LiveSize;

pub use actions::{preview_height_limit, PreviewPanelAction};

#[allow(clippy::too_many_arguments)]
pub fn render_preview_panel(
    ui: &mut egui::Ui,
    file: &FileEntry,
    multi_selection_count: usize,
    multi_selection_size: crate::app::folder_size_state::SelectionSizeSummary,
    selected_thumbnail: Option<&egui::TextureHandle>,
    selected_gif: Option<&mut crate::ui::components::media_preview::GifPlayer>,
    media_preview: Option<&mut MediaPreview>,
    metadata: Option<&MediaMetadata>,
    texture_cache_peek: Option<egui::TextureHandle>, // Output of cache.peek
    is_metadata_loading: bool,
    folder_summary: Option<crate::app::folder_size_state::FolderContentSummary>,
    is_folder_size_loading: bool,
    is_folder_size_failed: bool,
    is_folder_size_suspended: bool,
    live_file_size_cache: &mut crate::app::live_file_size::LiveFileSizeCache,
    live_file_size_loading: &mut crate::app::live_file_size::ActiveLiveFileSizeRequests,
    live_file_size_req_sender: &std::sync::mpsc::Sender<
        crate::app::live_file_size::LiveFileSizeRequest,
    >,
    file_hash_status: Option<Result<String, String>>,
    is_file_hash_loading: bool,
    is_recycle_bin_view: bool,
    item_icon_loader: &mut IconLoader,
    svg_manager: &mut SvgIconManager,
    frame: Option<&eframe::Frame>,
    is_owner: bool,
    is_failed: bool,
    tag_color: Option<egui::Color32>,
    tag_folder_count: Option<usize>,
    tag_file_count: Option<usize>,
    computer_storage: Option<(u64, u64)>,
) -> Option<PreviewPanelAction> {
    let bar_reserve = floating_bar_reserve(&ui.spacing().scroll);
    if multi_selection_count > 1 {
        reserve_scroll_bar(ui, bar_reserve);
        inspector::multi::render(ui, multi_selection_count, multi_selection_size);
        return None;
    }
    // Each later step's action replaces an earlier one, as it always did.
    let mut action = None;

    // 1. What the preview area shows.
    let ts_status = ts_preview::classify(ui.ctx(), file);
    let is_playable = ts_status.map_or_else(
        || {
            file.path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|extension| {
                    crate::infrastructure::windows::is_video_extension(extension)
                        || crate::infrastructure::windows::is_audio_extension(extension)
                })
        },
        |status| status == ts_preview::Status::Video,
    );
    // Switched-off thumbnails leave the type icon (video still plays).
    let thumbnail = if is_failed
        || !crate::ui::media_previews::thumbnails_enabled(ui.ctx())
        || !ts_preview::allows_thumbnail(file, ts_status)
    {
        None
    } else {
        selected_thumbnail.cloned().or(texture_cache_peek)
    };
    let visual = visual::choose(visual::Inputs {
        content: content_preview::content_kind(file, ui.ctx(), ts_status),
        gif: selected_gif,
        media_preview,
        is_playable,
        thumbnail,
    });
    let has_preview = visual.is_some();
    // The header and the preview stay in place; only the sections below them
    // scroll. A docked video's native window then never has to follow a
    // scroll, which it can only do a frame or two late. The preview gets at
    // most about half of the visible panel so the sections keep their room.
    actions::set_preview_height_limit(
        ui.ctx(),
        (ui.clip_rect().height() * PREVIEW_SHARE).max(MIN_PREVIEW_HEIGHT),
    );

    // A cached TS image alone must never enable source extraction.
    let can_regenerate = !file.is_dir
        && file.drive_info.is_none()
        && matches!(ts_status, None | Some(ts_preview::Status::Video))
        && file.is_media();

    // 2. Header.
    let icon = item_icon::resolve(
        ui.ctx(),
        file,
        is_recycle_bin_view,
        item_icon_loader,
        has_preview,
    );
    let mut buttons: Vec<Button> = details::analyze_button(file).into_iter().collect();
    if can_regenerate && !has_preview {
        buttons.push(Button {
            icon: SettingsIcon::Refresh,
            tooltip: rust_i18n::t!("inspector.regenerate_thumbnail").to_string(),
            action: PreviewPanelAction::RefreshThumbnail(file.path.clone()),
        });
    }
    if let Some(act) = header::render(
        ui,
        Header {
            path: file.path.clone(),
            texture: icon.texture,
            symbol: icon.symbol,
            tag_color,
            viewer: if has_preview {
                None
            } else {
                item_icon::viewer_for(file)
            },
            title: details::title(file),
            subtitle: details::subtitle(file),
            buttons,
        },
    ) {
        action = Some(act);
    }

    // 3. Preview.
    let mut blocks = Blocks::default();
    if let Some(visual) = visual {
        blocks.start(ui);
        if let Some(act) = visual::render(
            ui,
            file,
            visual,
            svg_manager,
            frame,
            is_owner,
            can_regenerate,
        ) {
            action = Some(act);
        }
    }

    // 4. Summary and properties, then 5. SHA-256 (on demand, real on-disk
    // files only).
    let mut live = LiveSize {
        cache: live_file_size_cache,
        loading: live_file_size_loading,
        sender: live_file_size_req_sender,
    };
    let body = details::Body {
        file,
        metadata,
        is_metadata_loading,
        folder_size: FolderSize {
            summary: folder_summary,
            is_loading: is_folder_size_loading,
            is_failed: is_folder_size_failed,
            is_suspended: is_folder_size_suspended,
        },
        listing_counts: tag_folder_count.zip(tag_file_count),
        computer_storage,
        follows_preview: has_preview,
    };
    // A media file's size, duration and resolution stay with the preview.
    let summary_pinned = details::render_pinned_summary(ui, &mut blocks, &body, &mut live);
    let mut render_rest = |ui: &mut egui::Ui| {
        let mut action = details::render_body(ui, &mut blocks, &body, &mut live, summary_pinned);
        if crate::app::file_hash::can_hash_file(file) {
            blocks.start(ui);
            if let Some(act) = inspector::hash::render(
                ui,
                &file.path,
                file_hash_status.as_ref(),
                is_file_hash_loading,
            ) {
                action = Some(act);
            }
        }
        ui.add_space(inspector::style::BLOCK_GAP);
        action
    };
    // The sections fill the rest of the visible panel; a window too short for
    // even that lets the whole panel scroll as before.
    let visible = ui.clip_rect().bottom() - ui.cursor().top();
    let rest_action = egui::ScrollArea::vertical()
        .id_salt(("preview_sections", &file.path))
        .max_height(visible.max(MIN_SECTIONS_HEIGHT))
        .auto_shrink([false, true])
        .show(ui, |ui| {
            reserve_scroll_bar(ui, bar_reserve);
            render_rest(ui)
        })
        .inner;
    if let Some(act) = rest_action {
        action = Some(act);
    }

    action
}

/// Height kept for the sections under the preview, however short the window.
const MIN_SECTIONS_HEIGHT: f32 = 120.0;
/// Share of the visible panel a preview may take.
const PREVIEW_SHARE: f32 = 0.45;
/// A preview never shrinks below this, however short the window.
const MIN_PREVIEW_HEIGHT: f32 = 120.0;

fn reserve_scroll_bar(ui: &mut egui::Ui, reserve: f32) {
    ui.set_max_width((ui.available_width() - reserve).max(0.0));
}

/// Width kept free on the right so the panel's floating scroll bar, at its
/// widest while hovered, never covers values or tiles. A floating bar takes
/// no layout space of its own, and its inner margin is the gap to the content.
fn floating_bar_reserve(scroll: &egui::style::ScrollStyle) -> f32 {
    if scroll.floating {
        scroll.bar_inner_margin + scroll.bar_width + scroll.bar_outer_margin
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::style::ScrollStyle;

    #[test]
    fn pending_ts_paints_the_selected_or_cached_texture_without_metadata() {
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let file = FileEntry::from_path("clip.ts".into(), false);
        let texture = ctx.load_texture(
            "thumbnail",
            egui::ColorImage::filled([512, 288], egui::Color32::BLACK),
            egui::TextureOptions::LINEAR,
        );
        let mut icons = IconLoader::new();
        let mut svg = SvgIconManager::new();
        let (sender, _receiver) = std::sync::mpsc::channel();
        for (selected, enabled) in [(false, true), (true, true), (true, false)] {
            crate::ui::media_previews::remember(&ctx, enabled, true);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(340.0, 720.0),
                )),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                render_preview_panel(
                    ui,
                    &file,
                    1,
                    Default::default(),
                    selected.then_some(&texture),
                    None,
                    None,
                    None,
                    (!selected).then(|| texture.clone()),
                    true,
                    None,
                    false,
                    false,
                    false,
                    &mut lru::LruCache::unbounded(),
                    &mut Default::default(),
                    &sender,
                    None,
                    false,
                    false,
                    &mut icons,
                    &mut svg,
                    None,
                    false,
                    false,
                    None,
                    None,
                    None,
                    None,
                );
            });
            let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
            let painted = primitives.iter().any(|shape| {
                matches!(&shape.primitive, egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture.id())
            });
            assert_eq!(
                ts_preview::status(&ctx, &file),
                Some(ts_preview::Status::Loading)
            );
            assert_eq!(painted, enabled);
        }
    }

    #[test]
    fn floating_bars_keep_their_full_width_and_gap_free() {
        let floating = ScrollStyle::floating();
        assert_eq!(
            floating_bar_reserve(&floating),
            floating.bar_inner_margin + floating.bar_width + floating.bar_outer_margin
        );
        assert!(floating_bar_reserve(&floating) > floating.bar_width);
        // Solid bars already take their own space in the layout.
        assert_eq!(floating_bar_reserve(&ScrollStyle::solid()), 0.0);
    }
}
