use super::badges::{render_sync_badge, render_tag_badge};
use super::*;

fn paint_texture(
    ui: &egui::Ui,
    tex_id: egui::TextureId,
    draw_rect: egui::Rect,
    tint: egui::Color32,
) {
    ui.painter().image(
        tex_id,
        draw_rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
}

/// Renders a directory slot
pub(super) fn render_directory_slot<O: ItemSlotOperations>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    ctx: &mut ItemSlotContext,
    ops: &mut O,
) {
    let item = ctx.item;
    let icon_tint = egui::Color32::WHITE.gamma_multiply(
        crate::ui::clipboard_feedback::icon_opacity(ui.ctx(), &item.path),
    );
    let item_path_text = item.path.to_string_lossy();
    // Switched-off previews draw like folders that skip media reads.
    let skip_media = ctx.skip_folder_media_reads
        || !crate::ui::media_previews::folder_previews_enabled(ui.ctx());
    if ctx.allow_thumbnail_requests && !ctx.is_recycle_bin_view && !skip_media {
        // --- LAZY LOAD TRIGGER ---
        // If no cover AND not yet scanned: Trigger Scan.
        if item.folder_cover.is_none() && ctx.scanned_folders.peek(&item.path).is_none() {
            ctx.scanned_folders.put(item.path.clone(), ());
            ops.request_folder_scan(item.path.clone());
        }

        // Folder previews are composed and cached separately. Do not enqueue the
        // raw cover thumbnail here, or every folder creates a second upload wave.
    }

    let has_registered_folder_icon = ctx.icon_loader.has_registered_folder_icon(&item_path_text);
    let is_special = has_registered_folder_icon
        || crate::infrastructure::onedrive::is_special_icon_folder(&item.path);
    let (folder_rect, text_rect) = ctx.layout.folder(rect, is_special);
    // Deriving this from screen coordinates could round a fractional width
    // across a bucket boundary as the item moves between columns.
    let folder_w = if ctx.layout.is_gallery() {
        folder_rect.width().round()
    } else {
        ctx.layout
            .options
            .layout
            .folder_width(ctx.layout.thumbnail_size)
    };
    let ppp = ui.pixels_per_point();
    let display_effective_px = (folder_w.max(1.0) * ppp.max(1.0)).ceil() as u32;
    let display_preview_bucket =
        crate::workers::thumbnail::processing::get_bucket_size(display_effective_px);
    let scroll_lod = ctx.low_res_folder_previews_while_scrolling && ctx.is_scrolling;
    let desired_preview_bucket = if scroll_lod {
        display_preview_bucket.min(256)
    } else {
        display_preview_bucket.max(crate::ui::theme::MIN_GRID_THUMBNAIL_BUCKET)
    };
    let min_effective_size_for_bucket = match desired_preview_bucket {
        0..=128 => 1,
        129..=256 => 129,
        257..=512 => 257,
        _ => 513,
    };
    let preview_request_size_px = if scroll_lod {
        min_effective_size_for_bucket
    } else {
        display_effective_px.max(min_effective_size_for_bucket)
    };
    let visual_folder_rect = scaled_visual_rect(folder_rect, ctx.hover_scale);

    // === FOLDER DRAWING ===

    // Special folders (Documents, Pictures, Desktop, etc.) always use their native
    // Windows icon — skip the composed preview entirely so it doesn't replace them.
    let registered_folder_icon = has_registered_folder_icon
        .then(|| {
            ctx.icon_loader.get_or_load_registered_folder_icon(
                ui.ctx(),
                crate::domain::icon_area::IconArea::Folders,
                &item_path_text,
            )
        })
        .flatten();
    if is_special {
        let icon = registered_folder_icon.or_else(|| {
            ctx.icon_loader
                .get_or_load_folder_path_icon(
                    ui.ctx(),
                    crate::domain::icon_area::IconArea::Folders,
                    &item_path_text,
                )
                .or_else(|| ctx.icon_loader.folder_icon().cloned())
        });
        if let Some(icon) = &icon {
            paint_texture(
                ui,
                icon.id(),
                layout::aspect_fit_rect(icon.size_vec2(), visual_folder_rect),
                icon_tint,
            );
        }
        ctx.drawn.icon = icon;
    } else {
        // Normal folders use composed previews only when a media cover was discovered.
        // We never prematurely clear loading state — the worker always returns a result.
        // For system folders (C:\Windows tree) and Recycle Bin, skip the preview cache
        // to avoid size jumps when the preview panel triggers an async compose.
        let native_preview = if ctx.is_recycle_bin_view || skip_media {
            None
        } else if !ctx.allow_thumbnail_requests {
            ctx.folder_preview_cache.peek(&item.path)
        } else {
            ctx.folder_preview_cache.get(&item.path)
        };
        let is_loading =
            !ctx.is_recycle_bin_view && ctx.folder_preview_loading.contains(&item.path);
        let has_cover = item.folder_cover.is_some();
        let needs_refresh = native_preview.is_some_and(|tex| {
            (tex.size()[0] as u32) < desired_preview_bucket
                || (!ctx.is_scrolling && tex.needs_recheck())
        });

        if has_cover && needs_refresh && ctx.allow_thumbnail_requests && !is_loading {
            const MAX_SCROLL_LOD_FOLDER_PREVIEW_REQUESTS_PER_FRAME: usize = 6;
            if !scroll_lod
                || *ctx.folder_preview_requests_this_frame
                    < MAX_SCROLL_LOD_FOLDER_PREVIEW_REQUESTS_PER_FRAME
            {
                if scroll_lod {
                    *ctx.folder_preview_requests_this_frame += 1;
                }
                ops.request_folder_preview_load(item.path.clone(), preview_request_size_px);
            }
        }

        // The card shows the plain folder icon, never the composed preview.
        ctx.drawn.icon = ctx.icon_loader.folder_icon().cloned();
        let paint_folder = |id, size, has_media| {
            let bounds = ctx
                .layout
                .folder_artwork_rect(size, visual_folder_rect, ppp, has_media);
            paint_texture(ui, id, bounds, icon_tint);
        };
        if let Some(tex) = native_preview {
            // The preview already contains the entire folder, including its edges.
            let size = ctx.icon_loader.folder_preview_layout_size(tex);
            paint_folder(tex.id(), size, tex.has_media);
            ctx.drawn.shows_thumbnail = true;
        } else {
            // If no native preview
            let is_virtual_path = ctx.is_recycle_bin_view
                || crate::infrastructure::windows::shell_folder::is_shell_navigation_path(
                    &item.path,
                    item.is_dir,
                );

            if is_virtual_path || skip_media {
                // Virtual paths (recycle bin, ZIP) or system folders (C:\Windows tree):
                // Use system folder icon directly, no preview composition.
                if let Some(sys_icon) = ctx.icon_loader.folder_icon() {
                    paint_folder(sys_icon.id(), sys_icon.size(), false);
                } else if is_virtual_path {
                    // Extra fallback for virtual paths: try item-specific icon
                    if let Some(icon) =
                        ctx.icon_loader
                            .get_or_load_icon(ui.ctx(), &item.path, true, false)
                    {
                        let icon_size = folder_w.min(folder_rect.height());
                        let icon_rect = egui::Rect::from_center_size(
                            folder_rect.center(),
                            egui::vec2(icon_size, icon_size),
                        );
                        let icon_rect = scaled_visual_rect(icon_rect, ctx.hover_scale);
                        ui.painter().image(
                            icon.id(),
                            icon_rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            icon_tint,
                        );
                    }
                }
            } else {
                // NORMAL FOLDER: request composed preview only after cover discovery.
                // Folders without media use the shared generic folder icon below.
                if has_cover && ctx.allow_thumbnail_requests && !is_loading {
                    const MAX_SCROLL_LOD_FOLDER_PREVIEW_REQUESTS_PER_FRAME: usize = 6;
                    if !scroll_lod
                        || *ctx.folder_preview_requests_this_frame
                            < MAX_SCROLL_LOD_FOLDER_PREVIEW_REQUESTS_PER_FRAME
                    {
                        if scroll_lod {
                            *ctx.folder_preview_requests_this_frame += 1;
                        }
                        ops.request_folder_preview_load(item.path.clone(), preview_request_size_px);
                    }
                }

                // While preview is missing/loading: show the shared generic folder icon.
                if let Some(icon) = ctx.icon_loader.grid_folder_icon() {
                    paint_folder(icon.id(), icon.size(), false);
                }
            }
        }
    }

    // Render sync status badge (OneDrive) for folders
    if !ctx.is_dense_mode {
        render_tag_badge(ui, folder_rect, ctx.item_tag_ids, ctx.tag_definitions);
        render_sync_badge(ui, folder_rect, item.sync_status);
    }

    // NOTE: Allocation for interaction is handled by caller using `rect`

    if !ctx.is_dense_mode {
        ctx.rename_name_rect = Some(text_rect);

        if ctx.is_renaming {
            if let Some(text) = &mut ctx.renaming_text {
                let response = ui.put(
                    text_rect,
                    egui::TextEdit::singleline(&mut **text)
                        .horizontal_align(egui::Align::Min)
                        .id_source("rename_input_dir"),
                );
                let text_menu_active = crate::ui::components::inline_rename::add_text_context_menu(
                    ui,
                    &response,
                    text,
                    ctx.focus_rename,
                );

                // On first focus: select all text (directories have no extension)
                if ctx.focus_rename {
                    response.request_focus();
                    if let Some(mut state) =
                        egui::widgets::text_edit::TextEditState::load(ui.ctx(), response.id)
                    {
                        let char_count = text.chars().count();
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::two(
                                egui::text::CCursor::new(0),
                                egui::text::CCursor::new(char_count),
                            )));
                        state.store(ui.ctx(), response.id);
                    }
                }

                let commit = (response.has_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                    || (response.lost_focus() && !text_menu_active.menu_active);
                if commit {
                    ops.rename_item(ctx.idx);
                }
            }
        }
    }
}

#[test]
fn only_open_previews_with_media_move_down_two_physical_pixels() {
    use crate::domain::folder_appearance::FolderPreviewStyle;
    use crate::domain::grid_preferences::{GridPreferences, ThumbnailLayout};
    use crate::infrastructure::folder_compose::FolderComposer;
    use egui::{pos2, vec2, Rect};
    use layout::GridLayout;

    let ctx = egui::Context::default();
    let mut icons = IconLoader::new();
    let composer = FolderComposer::try_new().unwrap();
    let (pixels, w, h) = composer.compose_empty();
    icons.set_folder_icon(&ctx, &pixels, w, h);
    icons.set_grid_folder_icon(&ctx, &composer);
    let plain = icons.grid_folder_icon().unwrap().size();
    let previews = [[128, 87], [256, 173], [512, 346], [1024, 692]].map(|size| {
        let image = egui::ColorImage::filled(size, egui::Color32::WHITE);
        ctx.load_texture("preview", image, egui::TextureOptions::LINEAR)
    });
    let _ = ctx.run_ui(Default::default(), |ui| {
        for layout in [
            ThumbnailLayout::Normal,
            ThumbnailLayout::Compact,
            ThumbnailLayout::Gallery,
            ThumbnailLayout::Square,
        ] {
            let options = GridPreferences {
                layout,
                folder_style: FolderPreviewStyle::Open,
                ..Default::default()
            };
            for zoom in [96.0, 104.0, 128.5, 136.0, 150.0, 168.0, 256.0, 512.0] {
                let grid = GridLayout::new(ui, zoom, options, false);
                let mut classic = grid;
                classic.options.folder_style = FolderPreviewStyle::Classic;
                let size = if grid.is_gallery() {
                    vec2(zoom * w as f32 / h as f32, zoom) + grid.gallery_trim()
                } else {
                    grid.item_size
                };
                let slot = |column: f32| {
                    let x = 13.25 + column * (size.x + grid.padding);
                    let card = Rect::from_min_size(pos2(x, 8.75), size);
                    scaled_visual_rect(grid.folder(grid.content_rect(card), false).0, 1.0)
                };
                for ppp in [1.0, 1.25, 1.5, 2.0] {
                    let pixels = |rect: Rect| {
                        (rect.max.to_vec2() * ppp).round() - (rect.min.to_vec2() * ppp).round()
                    };
                    let reference = grid.folder_artwork_rect(plain, slot(0.0), ppp, false);
                    if matches!(layout, ThumbnailLayout::Normal | ThumbnailLayout::Compact)
                        && zoom == 256.0
                        && ppp == 2.0
                    {
                        assert_eq!(pixels(reference), vec2(435.0, 294.0));
                    }
                    for preview in &previews {
                        let artwork = icons.folder_preview_layout_size(preview);
                        let empty = grid.folder_artwork_rect(artwork, slot(0.0), ppp, false);
                        let closed = classic.folder_artwork_rect(artwork, slot(0.0), ppp, true);
                        assert_eq!(reference, empty);
                        assert_eq!(reference, closed);
                        for col in [0.0, 1.0, 4.0, 9.0] {
                            let next = grid.folder_artwork_rect(artwork, slot(col), ppp, true);
                            assert_eq!(
                                pixels(reference),
                                pixels(next),
                                "{layout:?} at zoom {zoom} and scale {ppp}, column {col}"
                            );
                            let normal = grid.folder_artwork_rect(plain, slot(col), ppp, false);
                            assert_eq!(next.left(), normal.left());
                            assert_eq!(next.right(), normal.right());
                            assert!(((next.top() - reference.top()) * ppp - 2.0).abs() < 0.001);
                            assert!(
                                ((next.bottom() - reference.bottom()) * ppp - 2.0).abs() < 0.001
                            );
                        }
                    }
                }
            }
        }
    });
}
