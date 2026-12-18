use eframe::egui;
use std::path::PathBuf;

pub enum PreviewPanelAction {
    RefreshThumbnail(PathBuf),
    CalculateFolderSize(PathBuf),
    RequestPlay(PathBuf),
    VolumeChanged(f32),
    /// Detach the current video to a standalone OS window.
    /// Carries (path, current_position, current_volume).
    DetachVideo {
        path: PathBuf,
        position: f64,
        volume: f32,
    },
    /// Navigate to the clicked breadcrumb segment (a parent folder on disk).
    NavigateTo(PathBuf),
    /// User requested an on-demand SHA-256 calculation for the selected file.
    CalculateFileHash(PathBuf),
    /// User requested the disk usage analyzer for a local NTFS drive.
    AnalyzeDrive(char),
}

pub const PREVIEW_MAX_HEIGHT: f32 = 240.0;

fn preview_height_limit_id() -> egui::Id {
    egui::Id::new("details_preview_height_limit")
}

/// Height the panel gives its preview this frame (about half of what is
/// visible); set by the panel before it draws the preview.
pub(super) fn set_preview_height_limit(ctx: &egui::Context, limit: f32) {
    ctx.data_mut(|data| data.insert_temp(preview_height_limit_id(), limit));
}

/// Tallest an image, poster, PDF page or player may be in the panel now.
pub fn preview_max_height(ctx: &egui::Context) -> f32 {
    PREVIEW_MAX_HEIGHT.min(preview_height_limit(ctx))
}

/// The panel's height limit for previews; previews with their own taller
/// maximum (text, Markdown, the video player) also stay within it.
pub fn preview_height_limit(ctx: &egui::Context) -> f32 {
    ctx.data(|data| data.get_temp::<f32>(preview_height_limit_id()))
        .unwrap_or(f32::INFINITY)
}
