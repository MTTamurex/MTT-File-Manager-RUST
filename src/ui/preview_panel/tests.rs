use super::*;
use crate::domain::file_tag::TagColor;
use eframe::egui::style::ScrollStyle;

fn panel_output(
    ctx: &egui::Context,
    file: &FileEntry,
    tags: &[&FileTag],
    selection_count: usize,
    selected: Option<&egui::TextureHandle>,
    cached: Option<&egui::TextureHandle>,
    metadata: Option<&MediaMetadata>,
) -> egui::FullOutput {
    let mut icons = IconLoader::new();
    let mut svg = SvgIconManager::new();
    let (sender, _receiver) = std::sync::mpsc::channel();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(340.0, 720.0),
        )),
        ..Default::default()
    };
    ctx.run_ui(input, |ui| {
        render_preview_panel(
            ui,
            file,
            tags,
            selection_count,
            Default::default(),
            selected,
            None,
            None,
            metadata,
            cached.cloned(),
            file.is_media() && metadata.is_none(),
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
    })
}

fn tag(id: i64, name: &str, color: TagColor) -> FileTag {
    FileTag {
        id,
        name: name.into(),
        color,
        position: 0,
        parent_id: None,
    }
}

fn visible_label(output: &egui::FullOutput, text: &str) -> Option<egui::Rect> {
    output.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == text => {
            let rect = egui::Rect::from_min_size(t.pos, t.galley.size());
            s.clip_rect.contains_rect(rect).then_some(rect)
        }
        _ => None,
    })
}

#[test]
fn files_and_folders_show_only_their_assigned_tags_in_order() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let definitions = [
        (1, tag(1, "Tag A", TagColor::Blue)),
        (2, tag(2, "Tag B", TagColor::Green)),
    ]
    .into_iter()
    .collect();
    let mut assignments = [
        ("file.bin".to_owned(), vec![2, 99, 1]),
        ("folder".to_owned(), vec![2]),
    ]
    .into_iter()
    .collect();
    let file = FileEntry::from_path("File.bin".into(), false);
    let folder = FileEntry::from_path("Folder".into(), true);
    let labels = |file: &FileEntry, assignments: &_, count| {
        let tags = tag_chips::for_item(file, assignments, &definitions);
        panel_output(&ctx, file, &tags, count, None, None, None)
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with("Tag ") => {
                    Some(text.galley.text().to_owned())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(labels(&file, &assignments, 1), ["Tag B", "Tag A"]);
    assert_eq!(labels(&folder, &assignments, 1), ["Tag B"]);
    assert!(labels(&file, &assignments, 2).is_empty());
    assert_eq!(labels(&folder, &assignments, 0), ["Tag B"]);
    assignments.remove("folder");
    assert!(labels(&folder, &assignments, 0).is_empty());
    assignments.insert("file.bin".into(), vec![99]);
    assert!(labels(&file, &assignments, 1).is_empty());
    assert!(labels(&file, &Default::default(), 1).is_empty());
}

#[test]
fn panel_and_tooltip_follow_tag_name_and_color_changes_on_the_same_item() {
    use crate::ui::views::file_tooltip::{entry_card, show, EntryCardInput};

    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    let item = FileEntry::from_path("clip.mp4".into(), false);
    let assignments = [("clip.mp4".to_owned(), vec![1])].into_iter().collect();
    let metadata = MediaMetadata {
        width: Some(1920),
        height: Some(1080),
        duration_100ns: Some(600_000_000),
        ..Default::default()
    };
    let mut definitions = rustc_hash::FxHashMap::default();
    for (name, color, media) in [
        ("Tag A", TagColor::Green, None),
        ("Tag A", TagColor::Green, Some(&metadata)),
        ("Tag B", TagColor::Custom([177, 43, 105]), Some(&metadata)),
    ] {
        definitions.insert(1, tag(1, name, color));
        let tags = tag_chips::for_item(&item, &assignments, &definitions);
        let panel = panel_output(&ctx, &item, &tags, 1, None, None, media);
        let resolution = visible_label(&panel, "1920 × 1080");
        assert_eq!(resolution.is_some(), media.is_some());
        if let Some(rect) = resolution {
            let label = visible_label(&panel, name).expect("tag must remain visible");
            assert!(label.top() > rect.bottom(), "tag overlaps media summary");
        }
        let card = entry_card(
            &ctx,
            EntryCardInput {
                item: &item,
                is_recycle_bin: false,
                icon: None,
                size: None,
                thumbnail: None,
                tag_assignments: &assignments,
                tag_definitions: &definitions,
            },
        );
        let hover = || {
            let input = egui::RawInput {
                events: vec![egui::Event::PointerMoved(egui::pos2(10.0, 10.0))],
                ..Default::default()
            };
            ctx.run_ui(input, |ui| show(ui, ui.id(), &card))
        };
        let _ = hover(); // Size the popup before inspecting its paint output.
        let tooltip = hover();
        for (view, output) in [("panel", &panel), ("tooltip", &tooltip)] {
            let label =
                visible_label(output, name).unwrap_or_else(|| panic!("{view} must show {name}"));
            let fill = color.to_color32().gamma_multiply(0.18);
            let tinted = output.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::Rect(r)
                    if r.rect.contains_rect(label) && r.fill == fill)
            });
            assert!(tinted, "{view} must use the current color of {name}");
        }
    }
}

#[test]
fn ts_panel_only_displays_video_metadata_after_confirmation() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let file = FileEntry::from_path("file.ts".into(), false);
    let metadata = MediaMetadata {
        width: Some(320),
        height: Some(180),
        duration_100ns: Some(40_000_000),
        ..Default::default()
    };
    for status in [
        ts_preview::Status::Loading,
        ts_preview::Status::Video,
        ts_preview::Status::Text,
    ] {
        ts_preview::set_status(&ctx, &file, status);
        let panel = panel_output(&ctx, &file, &[], 1, None, None, Some(&metadata));
        assert_eq!(
            visible_label(&panel, "320 × 180").is_some(),
            status == ts_preview::Status::Video
        );
    }
}

#[test]
fn ts_panel_waits_for_the_writer_without_animating_an_idle_window() {
    use crate::infrastructure::windows::file_flags::{
        clear_write_activity_for_path, mark_recent_write_activity,
    };
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let dir = tempfile::tempdir().unwrap();
    let file = FileEntry::from_path(dir.path().join("file.TS"), false);
    mark_recent_write_activity(&file.path);
    ts_preview::set_status(&ctx, &file, ts_preview::Status::Loading);
    let render = || panel_output(&ctx, &file, &[], 1, None, None, None);
    for _ in 0..4 {
        render();
    }
    let output = render();
    clear_write_activity_for_path(&file.path);
    let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert!(
        delay > std::time::Duration::ZERO && delay <= std::time::Duration::from_secs(5),
        "{delay:?}"
    );
}

#[test]
fn pending_ts_paints_the_selected_or_cached_texture_without_metadata() {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let file = FileEntry::from_path("clip.ts".into(), false);
    let texture = ctx.load_texture(
        "thumbnail",
        egui::ColorImage::filled([512, 288], egui::Color32::BLACK),
        egui::TextureOptions::LINEAR,
    );
    for (selected, enabled) in [(false, true), (true, true), (true, false)] {
        crate::ui::media_previews::remember(&ctx, enabled, true);
        let output = panel_output(
            &ctx,
            &file,
            &[],
            1,
            selected.then_some(&texture),
            (!selected).then_some(&texture),
            None,
        );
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
