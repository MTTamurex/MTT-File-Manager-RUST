//! Maps a file to the pack icon for its type.

use super::IconId;
use crate::app::disk_analysis_model::FileCategory;
use crate::ui::preview_panel::ts_preview::{self, Status};
use eframe::egui;
use std::path::Path;

/// Pack icon for a file; folders are handled by `places::location_icon`.
pub(crate) fn file_icon(ctx: &egui::Context, path: &Path) -> IconId {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_else(|| path.to_string_lossy());
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "ts" => match ts_preview::for_path(ctx, path) {
            Some(Status::Video) => IconId::FileVideo,
            Some(Status::Text) => IconId::FileCode,
            _ => IconId::File,
        },
        "pdf" => IconId::FilePdf,
        "xls" | "xlsx" | "xlsm" | "csv" | "ods" => IconId::FileSpreadsheet,
        "ppt" | "pptx" | "odp" => IconId::FilePresentation,
        "doc" | "docx" | "odt" | "rtf" | "epub" => IconId::FileDocument,
        "txt" | "md" | "log" | "ini" | "cfg" | "nfo" => IconId::FileText,
        "exe" | "msi" | "bat" | "cmd" | "com" | "scr" => IconId::FileExecutable,
        "lnk" | "url" => IconId::FileShortcut,
        "iso" | "img" | "vhd" | "vhdx" => IconId::FileDiskImage,
        "ttf" | "otf" | "woff" | "woff2" => IconId::FileFont,
        _ => match FileCategory::from_file_name(&name) {
            FileCategory::Video => IconId::FileVideo,
            FileCategory::Images => IconId::FileImage,
            FileCategory::Audio => IconId::FileAudio,
            FileCategory::Archives => IconId::FileArchive,
            FileCategory::Code => IconId::FileCode,
            FileCategory::Documents => IconId::FileDocument,
            FileCategory::System | FileCategory::Other => IconId::File,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(name: &str) -> IconId {
        file_icon(&egui::Context::default(), Path::new(name))
    }

    #[test]
    fn ts_icons_use_individual_signatures_instead_of_the_extension() {
        let ctx = egui::Context::default();
        let file = |name: &str| crate::domain::file_entry::FileEntry::from_path(name.into(), false);
        let text = file("source.TS");
        let video = file("clip.TS");
        assert_eq!(file_icon(&ctx, &text.path), IconId::File);
        ts_preview::set_status(&ctx, &video, Status::Video);
        ts_preview::set_status(&ctx, &text, Status::Text);
        assert_eq!(file_icon(&ctx, &text.path), IconId::FileCode);
        assert_eq!(file_icon(&ctx, &video.path), IconId::FileVideo);
        assert_ne!(
            ts_preview::shell_icon_path(&ctx, &text.path).extension(),
            ts_preview::shell_icon_path(&ctx, &video.path).extension()
        );
    }

    #[test]
    fn documents_map_to_specific_icons() {
        assert_eq!(icon("report.pdf"), IconId::FilePdf);
        assert_eq!(icon("sheet.xlsx"), IconId::FileSpreadsheet);
        assert_eq!(icon("data.csv"), IconId::FileSpreadsheet);
        assert_eq!(icon("slides.pptx"), IconId::FilePresentation);
        assert_eq!(icon("letter.docx"), IconId::FileDocument);
        assert_eq!(icon("notes.txt"), IconId::FileText);
        assert_eq!(icon("readme.md"), IconId::FileText);
    }

    #[test]
    fn media_archives_and_code_use_shared_categories() {
        assert_eq!(icon("photo.jpg"), IconId::FileImage);
        assert_eq!(icon("clip.mkv"), IconId::FileVideo);
        assert_eq!(icon("song.flac"), IconId::FileAudio);
        assert_eq!(icon("bundle.zip"), IconId::FileArchive);
        assert_eq!(icon("bundle.7z"), IconId::FileArchive);
        assert_eq!(icon("main.rs"), IconId::FileCode);
    }

    #[test]
    fn special_types_win_over_categories() {
        assert_eq!(icon("disk.iso"), IconId::FileDiskImage);
        assert_eq!(icon("setup.exe"), IconId::FileExecutable);
        assert_eq!(icon("setup.msi"), IconId::FileExecutable);
        assert_eq!(icon("app.lnk"), IconId::FileShortcut);
        assert_eq!(icon("site.url"), IconId::FileShortcut);
        assert_eq!(icon("font.ttf"), IconId::FileFont);
    }

    #[test]
    fn unknown_uppercase_and_archive_paths() {
        assert_eq!(icon("Makefile"), IconId::File);
        assert_eq!(icon("data.bin"), IconId::File);
        assert_eq!(icon("PHOTO.JPG"), IconId::FileImage);
        assert_eq!(icon(r"D:\file.zip\notes.txt"), IconId::FileText);
    }
}
