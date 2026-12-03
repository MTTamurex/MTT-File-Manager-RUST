use crate::app::folder_size_state::FolderContentSummary;
use crate::domain::file_entry::{is_path_inside_archive, FileEntry};
use crate::domain::special_paths::{COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};
use crate::infrastructure::windows::MediaMetadata;
use crate::ui::components::breadcrumb::breadcrumb_segments_for_path;
use crate::ui::preview_panel::actions::PreviewPanelAction;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;
use rust_i18n::t;

#[derive(Clone, Copy)]
struct LiveFileStat {
    checked_at: f64,
    size: u64,
}

fn resolve_live_file_size(
    ui: &egui::Ui,
    file: &FileEntry,
    is_metadata_loading: bool,
    live_file_size_cache: &mut crate::app::live_file_size::LiveFileSizeCache,
    live_file_size_loading: &mut crate::app::live_file_size::ActiveLiveFileSizeRequests,
    live_file_size_req_sender: &std::sync::mpsc::Sender<
        crate::app::live_file_size::LiveFileSizeRequest,
    >,
) -> u64 {
    if file.is_dir && !file.is_archive() {
        return file.size;
    }

    if is_metadata_loading && file.is_media() {
        return file.size;
    }

    let now = ui.input(|i| i.time);
    let cache_id = egui::Id::new("preview_live_file_size").with(&file.path);
    let mut resolved = file.size;

    ui.ctx().data_mut(|d| {
        let mut state = d
            .get_temp::<LiveFileStat>(cache_id)
            .unwrap_or(LiveFileStat {
                checked_at: -10.0,
                size: file.size,
            });

        if (now - state.checked_at) >= 1.0 {
            state.size = crate::app::live_file_size::resolve_cached_or_enqueue_live_file_size(
                &file.path,
                file.modified,
                file.size,
                live_file_size_cache,
                live_file_size_loading,
                live_file_size_req_sender,
            );
            state.checked_at = now;
            d.insert_temp(cache_id, state);
        }

        resolved = state.size;
    });

    resolved
}

#[allow(clippy::too_many_arguments)]
pub fn render_file_info_table(
    ui: &mut egui::Ui,
    file: &FileEntry,
    metadata: Option<&MediaMetadata>,
    folder_summary: Option<FolderContentSummary>,
    is_folder_size_loading: bool,
    is_folder_size_failed: bool,
    is_folder_size_suspended: bool,
    is_metadata_loading: bool,
    live_file_size_cache: &mut crate::app::live_file_size::LiveFileSizeCache,
    live_file_size_loading: &mut crate::app::live_file_size::ActiveLiveFileSizeRequests,
    live_file_size_req_sender: &std::sync::mpsc::Sender<
        crate::app::live_file_size::LiveFileSizeRequest,
    >,
    svg_manager: &mut SvgIconManager,
    tag_folder_count: Option<usize>,
    tag_file_count: Option<usize>,
    file_hash_status: Option<Result<String, String>>,
    is_file_hash_loading: bool,
    computer_storage: Option<(u64, u64)>,
) -> Option<PreviewPanelAction> {
    let mut action = None;

    ui.scope(|ui| {
        ui.set_max_width(ui.available_width());
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.set_max_width(ui.available_width());
            // True when the selected entry lives inside a Tag virtual view.
            // Computed up front because it gates both the breadcrumb and the
            // "Type" row below.
            let is_tag_view =
                crate::domain::special_paths::tag_id_from_view_path(&file.path.to_string_lossy())
                    .is_some();
            // The searched folder of a search results view.
            let search_base = crate::domain::special_paths::search_base_from_view_path(
                &file.path.to_string_lossy(),
            )
            .map(std::path::PathBuf::from);
            // 1. Filename Header (matches Explorer style)
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.add_space(5.0);

                // Show refresh button only for image/video files that generate thumbnails.
                // Folders and drives do not get this button.
                let has_button = !file.is_dir && file.drive_info.is_none() && file.is_media();
                // Reserve space for button if needed
                let button_width = if has_button { 22.0 } else { 0.0 };
                // Calculate available width for text
                let available_width = ui.available_width() - button_width - 5.0; // -5.0 for spacing/padding

                // 1. Text Region (Centered)
                ui.allocate_ui_with_layout(
                    egui::vec2(available_width, 0.0), // width=available, height=auto
                    egui::Layout::top_down(egui::Align::Center),
                    |ui| {
                        let display_name = if file.name == COMPUTER_VIEW_ID {
                            t!("nav.computer").to_string()
                        } else if file.name == crate::domain::special_paths::RECYCLE_BIN_VIEW_ID {
                            t!("nav.recycle_bin").to_string()
                        } else {
                            crate::ui::components::item_slot::display_name_for_item(file)
                                .to_string()
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&display_name).strong().size(15.0),
                            )
                            .wrap(),
                        );
                    },
                );

                // 2. Refresh Button (Right aligned) — only for media files
                if has_button {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ui.add_space(5.0); // Spacing between text and button
                        let icon_color = if ui.visuals().dark_mode {
                            [220, 220, 220, 255]
                        } else {
                            [60, 60, 60, 255]
                        };
                        if let Some(tex) = svg_manager.get_icon(ui.ctx(), "refresh", 32, icon_color)
                        {
                            if ui
                                .add(
                                    egui::Button::image(egui::Image::new(
                                        egui::load::SizedTexture::new(
                                            tex.id(),
                                            egui::vec2(16.0, 16.0),
                                        ),
                                    ))
                                    .frame(false),
                                )
                                .on_hover_text(t!("status_bar.reload_thumbnail"))
                                .clicked()
                            {
                                action =
                                    Some(PreviewPanelAction::RefreshThumbnail(file.path.clone()));
                            }
                        }
                    });
                }
            });

            // 1b. Clickable breadcrumb trail showing the parent path of the
            // selected item (the item's own name is already displayed in the
            // title above, so we drop the last segment to avoid duplication).
            // Skipped for virtual views (Computer / Recycle Bin root / Tag view)
            // and for archive-inside virtual paths. For Recycle Bin items we
            // show the parent of the original location.
            let path_for_breadcrumb: Option<std::path::PathBuf> = if search_base.is_some() {
                search_base.clone()
            } else if is_tag_view
                || file.name == COMPUTER_VIEW_ID
                || file.name == RECYCLE_BIN_VIEW_ID
                || file.drive_info.is_some()
                || is_path_inside_archive(file.path())
            {
                None
            } else if file.is_recycle_item() {
                file.recycle_original_path()
                    .and_then(|p| p.parent().map(|parent| parent.to_path_buf()))
                    .filter(|p| !p.as_os_str().is_empty())
            } else {
                file.path
                    .parent()
                    .map(|p| p.to_path_buf())
                    .filter(|p| !p.as_os_str().is_empty())
            };
            if let Some(target_path) = path_for_breadcrumb {
                let segments = breadcrumb_segments_for_path(&target_path);
                if !segments.is_empty() {
                    // Visual gap so the breadcrumb reads as separate from the
                    // bold title above.
                    ui.add_space(6.0);
                    // Center the trail across the panel width. We can't rely
                    // on a centered parent layout because the inner
                    // `horizontal_wrapped` fills the full available width.
                    // Instead, we measure the natural width and add a
                    // leading spacer that pushes the trail to the middle.
                    let available_width = ui.available_width();
                    let natural_width =
                        crate::ui::components::breadcrumb::measure_breadcrumb_trail(ui, &segments);
                    let x_offset = ((available_width - natural_width) / 2.0).max(0.0);
                    ui.horizontal(|ui| {
                        ui.add_space(x_offset);
                        if let Some(clicked) =
                            crate::ui::components::breadcrumb::render_breadcrumb_trail(
                                ui, &segments,
                            )
                        {
                            action = Some(PreviewPanelAction::NavigateTo(
                                std::path::PathBuf::from(clicked),
                            ));
                        }
                    });
                }
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(10.0);

            // HELPER: add_detail
            let add_detail = |ui: &mut egui::Ui, label: &str, value: String| {
                ui.horizontal_top(|ui| {
                    ui.add_sized(
                        egui::vec2(110.0, 0.0),
                        egui::Label::new(
                            egui::RichText::new(label).color(ui.visuals().weak_text_color()),
                        ),
                    );
                    ui.add(egui::Label::new(value).wrap());
                });
                ui.add_space(4.0);
            };

            // 2. Type (General)
            // `is_tag_view` is computed once at the top of this layout closure.
            if is_tag_view || search_base.is_some() {
                let view_type = if is_tag_view {
                    t!("file_info.tag_view_type")
                } else {
                    t!("file_info.search_view_type")
                };
                add_detail(ui, &t!("file_info.type"), view_type.to_string());
                if let (Some(folders), Some(files)) = (tag_folder_count, tag_file_count) {
                    add_detail(ui, &t!("file_info.subfolders"), folders.to_string());
                    add_detail(ui, &t!("file_info.files"), files.to_string());
                }
            } else if file.name == COMPUTER_VIEW_ID {
                // Windows 11 "System > About" style device + OS information.
                let spec = crate::infrastructure::windows::get_system_spec();

                if !spec.device_name.is_empty() {
                    add_detail(ui, &t!("file_info.device_name"), spec.device_name.clone());
                }
                let cpu = spec.cpu_display();
                if !cpu.is_empty() {
                    add_detail(ui, &t!("file_info.processor"), cpu);
                }
                if spec.total_ram_bytes > 0 {
                    add_detail(
                        ui,
                        &t!("file_info.installed_ram"),
                        crate::infrastructure::windows::format_size(spec.total_ram_bytes),
                    );
                }
                if let Some(gpu) = spec.gpu_display() {
                    add_detail(ui, &t!("file_info.graphics_card"), gpu);
                }
                let storage_text = match computer_storage {
                    Some((used, total)) => t!(
                        "file_info.storage_used_of_total",
                        used = crate::infrastructure::windows::format_size(used),
                        total = crate::infrastructure::windows::format_size(total)
                    )
                    .to_string(),
                    None => t!("file_info.calculating").to_string(),
                };
                add_detail(ui, &t!("file_info.storage_label"), storage_text);

                // Motherboard + BIOS (SMBIOS data), CPU-Z style.
                let has_board =
                    !spec.board_manufacturer.is_empty() || !spec.board_product.is_empty();
                let has_bios = !spec.bios_vendor.is_empty()
                    || !spec.bios_version.is_empty()
                    || !spec.bios_release_date.is_empty()
                    || spec.firmware_is_uefi.is_some();
                let has_os = !spec.os_edition.is_empty()
                    || !spec.os_version.is_empty()
                    || !spec.os_build.is_empty();

                if has_board || has_bios {
                    ui.add_space(12.0);
                }
                if has_board {
                    if !spec.board_product.is_empty() {
                        add_detail(ui, &t!("file_info.board_model"), spec.board_product.clone());
                    }
                    if !spec.board_manufacturer.is_empty() {
                        add_detail(
                            ui,
                            &t!("file_info.board_manufacturer"),
                            spec.board_manufacturer.clone(),
                        );
                    }
                }
                if has_bios {
                    if has_board {
                        ui.add_space(6.0);
                    }
                    if !spec.bios_vendor.is_empty() {
                        add_detail(ui, &t!("file_info.bios_brand"), spec.bios_vendor.clone());
                    }
                    if !spec.bios_version.is_empty() {
                        add_detail(ui, &t!("file_info.bios_version"), spec.bios_version.clone());
                    }
                    if !spec.bios_release_date.is_empty() {
                        add_detail(
                            ui,
                            &t!("file_info.bios_date"),
                            crate::infrastructure::windows::format_bios_date(
                                &spec.bios_release_date,
                            ),
                        );
                    }
                    if let Some(uefi) = spec.firmware_is_uefi {
                        add_detail(
                            ui,
                            &t!("file_info.bios_mode"),
                            if uefi {
                                t!("file_info.bios_mode_uefi").to_string()
                            } else {
                                t!("file_info.bios_mode_legacy").to_string()
                            },
                        );
                    }
                }

                // Windows info always last.
                if has_os {
                    ui.add_space(12.0);

                    if !spec.os_edition.is_empty() {
                        add_detail(ui, &t!("file_info.os_edition"), spec.os_edition.clone());
                    }
                    if !spec.os_version.is_empty() {
                        add_detail(ui, &t!("file_info.os_version"), spec.os_version.clone());
                    }
                    if !spec.os_build.is_empty() {
                        add_detail(ui, &t!("file_info.os_build"), spec.os_build.clone());
                    }
                }
            } else if let Some(drive) = &file.drive_info {
                add_detail(ui, &t!("file_info.type"), format!("{:?}", drive.drive_type));
            } else if file.is_dir {
                if let Some(label) = crate::domain::file_entry::archive_type_label(&file.name) {
                    add_detail(ui, &t!("file_info.type"), label);
                } else {
                    add_detail(
                        ui,
                        &t!("file_info.type"),
                        t!("file_info.folder").to_string(),
                    );
                }
            } else {
                let ext = file
                    .path
                    .extension()
                    .map(|e| e.to_string_lossy().to_string().to_uppercase())
                    .unwrap_or_else(|| t!("file_info.file_unknown").to_string());
                add_detail(
                    ui,
                    &t!("file_info.type"),
                    t!("file_info.file_generic", ext = ext).to_string(),
                );
            }

            // 3. File Metadata (Date/Size)
            if file.drive_info.is_none()
                && file.name != COMPUTER_VIEW_ID
                && file.name != RECYCLE_BIN_VIEW_ID
                && !is_tag_view
                && search_base.is_none()
            {
                let is_recycle_item = file.is_recycle_item();
                // Virtual folders inside archives are not real filesystem directories,
                // so subtree metrics are not meaningful there. Archive files themselves
                // should still show their own file size like any other file.
                let is_virtual_archive_folder = file.is_dir
                    && !file.is_archive()
                    && crate::domain::file_entry::is_path_inside_archive(file.path());
                let show_folder_aggregate_details =
                    file.is_dir && !file.is_archive() && !is_virtual_archive_folder;
                let (date_label, date_value) = if is_recycle_item {
                    let value = if file.modified > 0 {
                        crate::infrastructure::windows::format_date(file.modified)
                    } else {
                        file.deletion_date()
                            .map(crate::infrastructure::windows::format_metadata_date)
                            .unwrap_or_else(|| "-".to_string())
                    };
                    (t!("file_info.date_deleted").to_string(), value)
                } else {
                    (
                        t!("file_info.date_modified").to_string(),
                        crate::infrastructure::windows::format_date(file.modified),
                    )
                };
                add_detail(ui, &date_label, date_value);

                if !is_recycle_item {
                    if let Some(created) = file.created {
                        add_detail(
                            ui,
                            t!("file_info.date_created").as_ref(),
                            crate::infrastructure::windows::format_date(created),
                        );
                    }
                }

                if !is_virtual_archive_folder {
                    let folder_counts_complete = folder_summary
                        .map(|summary| summary.has_counts())
                        .unwrap_or(false);
                    let size_str = if show_folder_aggregate_details {
                        if is_folder_size_suspended {
                            t!("file_info.size_suspended_deletion").to_string()
                        } else if is_folder_size_failed {
                            t!("file_info.unavailable").to_string()
                        } else if let Some(summary) = folder_summary {
                            let formatted =
                                crate::infrastructure::windows::format_size(summary.total_size);
                            if is_folder_size_loading || !summary.has_counts() {
                                format!("{formatted} ({})", t!("file_info.calculating"))
                            } else {
                                formatted
                            }
                        } else {
                            t!("file_info.calculating").to_string()
                        }
                    } else if is_folder_size_suspended {
                        t!("file_info.size_suspended_deletion").to_string()
                    } else {
                        let live_size = resolve_live_file_size(
                            ui,
                            file,
                            is_metadata_loading,
                            live_file_size_cache,
                            live_file_size_loading,
                            live_file_size_req_sender,
                        );
                        crate::infrastructure::windows::format_size(live_size)
                    };

                    add_detail(ui, &t!("file_info.size"), size_str);

                    if show_folder_aggregate_details {
                        let subfolders = if is_folder_size_suspended {
                            "-".to_string()
                        } else if is_folder_size_failed {
                            t!("file_info.unavailable").to_string()
                        } else {
                            folder_summary
                                .and_then(|summary| summary.folder_count)
                                .map(|count| count.to_string())
                                .unwrap_or_else(|| t!("file_info.calculating").to_string())
                        };
                        add_detail(ui, &t!("file_info.subfolders"), subfolders);

                        let files = if is_folder_size_suspended {
                            "-".to_string()
                        } else if is_folder_size_failed {
                            t!("file_info.unavailable").to_string()
                        } else {
                            folder_summary
                                .and_then(|summary| summary.file_count)
                                .map(|count| count.to_string())
                                .unwrap_or_else(|| t!("file_info.calculating").to_string())
                        };
                        add_detail(ui, &t!("file_info.files"), files);
                    }

                    if show_folder_aggregate_details
                        && (folder_summary.is_none() || !folder_counts_complete)
                        && !is_folder_size_loading
                        && !is_folder_size_failed
                        && !is_folder_size_suspended
                    {
                        action = Some(PreviewPanelAction::CalculateFolderSize(file.path.clone()));
                    }
                }
            }

            // 4. Media Metadata (Images/Videos)
            if is_metadata_loading {
                add_detail(
                    ui,
                    &t!("file_info.metadata"),
                    t!("file_info.metadata_loading").to_string(),
                );
            } else if let Some(meta) = metadata {
                if let (Some(w), Some(h)) = (meta.width, meta.height) {
                    add_detail(ui, &t!("file_info.resolution"), format!("{} x {} px", w, h));
                }

                if let Some(fmt) = &meta.format {
                    add_detail(ui, &t!("file_info.format"), fmt.clone());
                }

                if let Some(codec) = &meta.video_codec {
                    add_detail(ui, &t!("file_info.video_codec"), codec.clone());
                }

                if let Some(codec) = &meta.audio_codec {
                    add_detail(ui, &t!("file_info.audio_codec"), codec.clone());
                }

                if let Some(br) = meta.audio_bitrate {
                    add_detail(
                        ui,
                        &t!("file_info.audio_bitrate"),
                        crate::infrastructure::windows::format_bitrate(br),
                    );
                }

                if let Some(channels) = meta.audio_channels {
                    let channel_name = match channels {
                        1 => t!("file_info.channel_mono").to_string(),
                        2 => t!("file_info.channel_stereo").to_string(),
                        6 => "5.1".to_string(),
                        8 => "7.1".to_string(),
                        _ => t!("file_info.channel_other").to_string(),
                    };
                    add_detail(
                        ui,
                        &t!("file_info.channels"),
                        format!("{} ({})", channels, channel_name),
                    );
                }

                if let Some(d) = meta.duration_100ns {
                    add_detail(
                        ui,
                        &t!("file_info.duration"),
                        crate::infrastructure::windows::format_media_duration(d),
                    );
                }

                if let Some(fps) = meta.frame_rate {
                    add_detail(ui, &t!("file_info.frame_rate"), format!("{:.2} fps", fps));
                }

                let mut bitrate_to_show = meta.bitrate;
                if bitrate_to_show.unwrap_or(0) == 0 {
                    if let Some(d) = meta.duration_100ns {
                        bitrate_to_show =
                            crate::infrastructure::windows::approximate_bitrate(file.size, d);
                    }
                }
                if let Some(bps) = bitrate_to_show.filter(|&b| b > 0) {
                    add_detail(
                        ui,
                        &t!("file_info.bitrate"),
                        crate::infrastructure::windows::format_bitrate(bps),
                    );
                }

                if let Some(maker) = &meta.camera_maker {
                    add_detail(ui, &t!("file_info.camera_maker"), maker.clone());
                }
                if let Some(model) = &meta.camera_model {
                    add_detail(ui, &t!("file_info.camera_model"), model.clone());
                }
                if let Some(date) = &meta.date_taken {
                    add_detail(
                        ui,
                        &t!("file_info.capture_date"),
                        crate::infrastructure::windows::format_metadata_date(date),
                    );
                }
                if let Some(f) = &meta.f_stop {
                    add_detail(ui, &t!("file_info.fstop"), f.clone());
                }
                if let Some(e) = &meta.exposure_time {
                    add_detail(ui, &t!("file_info.exposure"), e.clone());
                }
                if let Some(iso) = meta.iso_speed {
                    add_detail(ui, &t!("file_info.iso"), format!("ISO-{}", iso));
                }
                if let Some(f) = &meta.focal_length {
                    add_detail(ui, &t!("file_info.focal_length"), f.clone());
                }
                if let Some(a) = &meta.max_aperture {
                    add_detail(ui, &t!("file_info.aperture"), a.clone());
                }
                if let Some(m) = &meta.metering_mode {
                    add_detail(ui, &t!("file_info.metering"), m.clone());
                }
                if let Some(f) = &meta.flash_mode {
                    add_detail(ui, &t!("file_info.flash"), f.clone());
                }
                if let Some(s) = &meta.subject {
                    add_detail(ui, &t!("file_info.subject"), s.clone());
                }
                if let Some(depth) = meta.color_depth {
                    add_detail(ui, &t!("file_info.bit_depth"), format!("{} bits", depth));
                }
                if let Some(sr) = meta.audio_sample_rate {
                    add_detail(ui, &t!("file_info.sample_rate"), format!("{} Hz", sr));
                }
                if let Some(title) = &meta.track_title {
                    add_detail(ui, &t!("file_info.track_title"), title.clone());
                }
                if let Some(artist) = &meta.artist {
                    add_detail(ui, &t!("file_info.artist"), artist.clone());
                }
                if let Some(album) = &meta.album {
                    add_detail(ui, &t!("file_info.album"), album.clone());
                }
                if let Some(genre) = &meta.genre {
                    add_detail(ui, &t!("file_info.genre"), genre.clone());
                }
                if let Some(year) = meta.year {
                    add_detail(ui, &t!("file_info.year"), year.to_string());
                }
            }

            // 5. Drive Details
            if let Some(drive) = &file.drive_info {
                let used_space = drive.total_space.saturating_sub(drive.free_space);

                add_detail(
                    ui,
                    &t!("file_info.used_space"),
                    crate::infrastructure::windows::format_size(used_space),
                );
                add_detail(
                    ui,
                    &t!("file_info.free_space"),
                    crate::infrastructure::windows::format_size(drive.free_space),
                );
                add_detail(
                    ui,
                    &t!("file_info.total_space"),
                    crate::infrastructure::windows::format_size(drive.total_space),
                );
                add_detail(
                    ui,
                    &t!("file_info.filesystem"),
                    if drive.file_system.is_empty() {
                        t!("file_info.unknown_date").to_string()
                    } else {
                        drive.file_system.clone()
                    },
                );

                super::drive_details::render_drive_details(ui, file, &add_detail);
            }

            // 6. File hash (SHA-256, on-demand). Only for real on-disk files
            // that are not part of any virtual view, archive-inside path, or
            // recycle bin entry.
            let show_file_hash = crate::app::file_hash::can_hash_file(file);

            if show_file_hash {
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);
                ui.horizontal_top(|ui| {
                    ui.add_sized(
                        egui::vec2(110.0, 0.0),
                        egui::Label::new(
                            egui::RichText::new(t!("file_info.sha256").to_string())
                                .color(ui.visuals().weak_text_color()),
                        ),
                    );
                    match file_hash_status {
                        Some(Ok(hash)) => {
                            let mut job = egui::text::LayoutJob::default();
                            job.append(
                                hash.as_str(),
                                0.0,
                                egui::TextFormat {
                                    font_id: egui::FontId::monospace(11.0),
                                    color: ui.visuals().text_color(),
                                    ..Default::default()
                                },
                            );
                            ui.vertical(|ui| {
                                let response = ui
                                    .add(egui::Label::new(job).wrap().sense(egui::Sense::click()))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(t!("file_info.sha256_copy").to_string());
                                if response.clicked() {
                                    ui.ctx().copy_text(hash.clone());
                                }

                                let recalc_btn = egui::Button::new(
                                    egui::RichText::new(
                                        t!("file_info.sha256_recalculate").to_string(),
                                    )
                                    .color(ui.visuals().hyperlink_color),
                                )
                                .frame(false)
                                .sense(egui::Sense::click());
                                if ui
                                    .add(recalc_btn)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    action = Some(PreviewPanelAction::CalculateFileHash(
                                        file.path.clone(),
                                    ));
                                }
                            });
                        }
                        Some(Err(_)) => {
                            ui.vertical(|ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            t!("file_info.unavailable").to_string(),
                                        )
                                        .color(ui.visuals().weak_text_color()),
                                    )
                                    .wrap(),
                                );

                                let retry_btn = egui::Button::new(
                                    egui::RichText::new(t!("file_info.sha256_retry").to_string())
                                        .color(ui.visuals().hyperlink_color),
                                )
                                .frame(false)
                                .sense(egui::Sense::click());
                                if ui
                                    .add(retry_btn)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    action = Some(PreviewPanelAction::CalculateFileHash(
                                        file.path.clone(),
                                    ));
                                }
                            });
                        }
                        None => {
                            if is_file_hash_loading {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            t!("file_info.calculating").to_string(),
                                        )
                                        .color(ui.visuals().weak_text_color()),
                                    )
                                    .wrap(),
                                );
                            } else {
                                let label_text = t!("file_info.sha256_calculate").to_string();
                                let calc_btn = egui::Button::new(
                                    egui::RichText::new(label_text)
                                        .color(ui.visuals().hyperlink_color),
                                )
                                .frame(false)
                                .sense(egui::Sense::click());
                                if ui
                                    .add(calc_btn)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    action = Some(PreviewPanelAction::CalculateFileHash(
                                        file.path.clone(),
                                    ));
                                }
                            }
                        }
                    }
                });
            }
        });
    });

    action
}
