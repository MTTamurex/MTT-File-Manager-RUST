use super::actions::PreviewPanelAction;
use super::inspector::preview_frame;
use super::ts_preview::Status as TsStatus;
use crate::domain::file_entry::FileEntry;
use crate::ui::components::settings_ui::SettingsIcon;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;
#[cfg(test)]
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub(super) enum ContentKind {
    Markdown,
    Text,
    Pdf,
    Svg,
    Loading,
    Unavailable,
}

pub(super) fn content_kind(
    file: &FileEntry,
    ctx: &egui::Context,
    ts_status: Option<TsStatus>,
) -> Option<ContentKind> {
    if file.is_dir || crate::domain::file_entry::is_path_inside_archive(&file.path) {
        return None;
    }
    if let Some(status) = ts_status {
        return match status {
            TsStatus::Video => None,
            TsStatus::Text => Some(ContentKind::Text),
            TsStatus::Loading => Some(ContentKind::Loading),
            TsStatus::Unavailable => Some(ContentKind::Unavailable),
        };
    }

    let extension = file
        .path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    if extension.eq_ignore_ascii_case("pdf") {
        Some(ContentKind::Pdf)
    } else if extension.eq_ignore_ascii_case("svg") {
        Some(ContentKind::Svg)
    } else if crate::ui::preview_panel::markdown_preview::is_markdown(&file.path) {
        Some(ContentKind::Markdown)
    } else if crate::ui::preview_panel::text_preview::is_previewable(&file.path, ctx) {
        Some(ContentKind::Text)
    } else {
        None
    }
}

/// Renders the content preview of `file` in the panel's preview frame.
/// `regenerate`: the thumbnail refresh button belongs to this preview.
pub(super) fn render(
    ui: &mut egui::Ui,
    file: &FileEntry,
    kind: ContentKind,
    svg_manager: &mut SvgIconManager,
    regenerate: bool,
) -> Option<PreviewPanelAction> {
    match kind {
        ContentKind::Markdown => super::markdown_preview::render_markdown_preview(ui, file),
        ContentKind::Text => super::text_preview::render_text_preview(ui, file),
        ContentKind::Pdf => super::pdf_preview::render_pdf_preview(ui, file, svg_manager),
        ContentKind::Svg => {
            return super::svg_preview::render_svg_preview(ui, file, svg_manager, regenerate);
        }
        ContentKind::Loading | ContentKind::Unavailable => {
            let loading = matches!(kind, ContentKind::Loading);
            let text = if loading {
                rust_i18n::t!("preview.content_loading")
            } else {
                rust_i18n::t!("preview.content_unavailable")
            };
            let (action, ()) = preview_frame::show(
                ui,
                SettingsIcon::Eye,
                &rust_i18n::t!("inspector.preview"),
                |ui| {
                    if regenerate {
                        preview_frame::regenerate_button(ui, &file.path, false)
                    } else {
                        None
                    }
                },
                |ui| {
                    // Waiting for a writer has its own deadline. An animated
                    // spinner would repaint throughout the entire guard.
                    if loading && super::ts_preview::waiting_for_write(ui.ctx(), &file.path) {
                        ui.weak(text.as_ref());
                    } else {
                        preview_frame::status(ui, &text, loading);
                    }
                },
            );
            return action;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, is_dir: bool) -> FileEntry {
        FileEntry {
            path: Path::new(path).to_path_buf(),
            name: Path::new(path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            is_dir,
            size: 0,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: crate::domain::file_entry::SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        }
    }

    #[test]
    fn classifies_supported_content_and_excludes_folders() {
        let ctx = eframe::egui::Context::default();
        assert!(matches!(
            content_kind(&entry("document.pdf", false), &ctx, None),
            Some(ContentKind::Pdf)
        ));
        assert!(matches!(
            content_kind(&entry("notes.md", false), &ctx, None),
            Some(ContentKind::Markdown)
        ));
        assert!(matches!(
            content_kind(&entry("source.rs", false), &ctx, None),
            Some(ContentKind::Text)
        ));
        assert!(matches!(
            content_kind(&entry("drawing.svg", false), &ctx, None),
            Some(ContentKind::Svg)
        ));
        assert!(content_kind(&entry("notes.md", true), &ctx, None).is_none());
    }

    #[test]
    fn archive_entries_do_not_start_content_previews() {
        assert!(content_kind(
            &entry("archive.zip\\folder\\notes.md", false),
            &egui::Context::default(),
            None,
        )
        .is_none());
    }

    #[test]
    fn transport_streams_fall_through_to_media_and_typescript_uses_text() {
        let ctx = egui::Context::default();
        let file = entry("file.TS", false);
        assert!(content_kind(&file, &ctx, Some(TsStatus::Video)).is_none());
        assert!(matches!(
            content_kind(&file, &ctx, Some(TsStatus::Text)),
            Some(ContentKind::Text)
        ));
        assert!(matches!(
            content_kind(&file, &ctx, Some(TsStatus::Loading)),
            Some(ContentKind::Loading)
        ));
    }
}
