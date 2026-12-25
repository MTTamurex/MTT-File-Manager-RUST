//! Native PDF viewer — renders via Pdfium.
//!
//! Spawns a dedicated process (same executable with `--pdf-viewer` flag)
//! so the viewer is fully independent from the main file-manager window.
//!
//! ## Security
//!
//! - Path validation: blocks UNC paths, null bytes, path traversal (`..`),
//!   and non-`.pdf` extensions before any file I/O.
//! - File size limit: rejects files larger than [`MAX_PDF_FILE_SIZE`].
//! - Memory budget: texture cache is bounded by [`viewer_app::TEXTURE_MEMORY_BUDGET`];
//!   oldest/furthest pages are evicted when exceeded.

use std::path::{Path, PathBuf};

use crate::viewer_runtime::{apply_saved_locale, build_viewer_native_options, is_saved_theme_dark};

mod document_state;
mod ocr;
mod render_worker;
mod renderer;
mod search;
mod search_panel;
mod selection;
mod sidebar;
mod status_bar;
mod toolbar;
mod viewer_app;

/// Maximum PDF file size accepted by the viewer (512 MB).
const MAX_PDF_FILE_SIZE: u64 = 512 * 1024 * 1024;

/// Scroll speed for physical mouse-wheel line events in the PDF viewer.
const PDF_VIEWER_LINE_SCROLL_SPEED: f32 = 120.0;

// ── Path validation ───────────────────────────────────────────────────────────────

/// Check the spelling before resolving a relative path or doing file I/O.
///
/// Checks:
/// 1. No null bytes
/// 2. No path traversal components (`..`, `.`)
/// 3. Not a UNC/network path
/// 4. Extension is `.pdf` (case-insensitive)
fn validate_pdf_path_syntax(path: &Path) -> Result<(), String> {
    let path_str = path.to_string_lossy();

    // 1. Null bytes
    if path_str.contains('\0') {
        return Err(rust_i18n::t!("pdfviewer.invalid_null").to_string());
    }

    // 2. Path traversal
    for component in path.components() {
        if matches!(
            component,
            std::path::Component::ParentDir | std::path::Component::CurDir
        ) {
            return Err(rust_i18n::t!(
                "pdfviewer.invalid_traversal",
                component = component.as_os_str().to_string_lossy().to_string()
            )
            .to_string());
        }
    }

    // 3. Block UNC / network paths
    if matches!(path_str.as_bytes(), [b'\\' | b'/', b'\\' | b'/', ..]) {
        return Err(rust_i18n::t!("pdfviewer.network_path").to_string());
    }

    // 4. Extension check
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if !ext.eq_ignore_ascii_case("pdf") {
        return Err(rust_i18n::t!("pdfviewer.invalid_extension", ext = ext).to_string());
    }

    Ok(())
}

fn validate_pdf_path(path: &Path) -> Result<(), String> {
    validate_pdf_path_syntax(path)?;
    validate_pdf_metadata(path, std::fs::metadata(path))
}

fn validate_pdf_metadata(
    path: &Path,
    metadata: std::io::Result<std::fs::Metadata>,
) -> Result<(), String> {
    let meta = match metadata {
        Ok(meta) if meta.is_file() => meta,
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(
                rust_i18n::t!("pdfviewer.metadata_read_failed", error = e.to_string()).to_string(),
            )
        }
        _ => {
            return Err(rust_i18n::t!(
                "pdfviewer.file_not_found",
                path = path.display().to_string()
            )
            .to_string())
        }
    };
    if meta.len() > MAX_PDF_FILE_SIZE {
        return Err(rust_i18n::t!(
            "pdfviewer.file_too_large",
            size_mb = format!("{:.1}", meta.len() as f64 / (1024.0 * 1024.0)),
            max_mb = (MAX_PDF_FILE_SIZE / (1024 * 1024)).to_string()
        )
        .to_string());
    }
    Ok(())
}

pub(crate) use renderer::{render_in_helper, render_preview_page, PdfPreviewPage};

/// Open a PDF in a new standalone viewer process (fire-and-forget).
pub fn open_pdf_viewer(path: PathBuf) {
    // Validate the path before spawning a child process.
    if let Err(e) = validate_pdf_path(&path) {
        log::error!(
            "[PDF-VIEWER] path validation failed for '{}': {}",
            path.display(),
            e
        );
        return;
    }

    let exe = match std::env::current_exe() {
        Ok(v) => v,
        Err(err) => {
            log::error!(
                "[PDF-VIEWER] failed to locate current executable for spawn: {}",
                err
            );
            return;
        }
    };

    match crate::viewer_runtime::backend::viewer_command(exe)
        .and_then(|mut command| command.arg("--pdf-viewer").arg(&path).spawn())
    {
        Ok(child) => crate::viewer_processes::register(child),
        Err(err) => {
            log::error!(
                "[PDF-VIEWER] failed to spawn viewer for '{}': {}",
                path.display(),
                err
            );
        }
    }
}

/// Entry-point called when the process is started with `--pdf-viewer <path>`.
pub fn run_standalone(path: PathBuf) -> eframe::Result<()> {
    apply_saved_locale();

    // Validate path again in the child process (defense in depth — the child
    // receives the path from the command line which could be tampered with).
    if let Err(e) = validate_pdf_path(&path) {
        log::error!("[PDF-VIEWER] path validation failed: {}", e);
        // Show error in a GUI window instead of silently exiting
        return show_error_window(&e);
    }

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| rust_i18n::t!("pdfviewer.title").to_string());

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(rust_i18n::t!("pdfviewer.title_with_file", name = file_name).to_string())
        .with_inner_size([1024.0, 768.0])
        .with_visible(false)
        .with_resizable(true)
        .with_decorations(true)
        .with_app_id("mtt-file-manager-pdf-viewer");

    if let Ok(img) = image::load_from_memory(crate::embedded_assets::APP_ICON_PNG) {
        let resized = img.resize_exact(256, 256, image::imageops::FilterType::CatmullRom);
        let rgba = resized.to_rgba8();
        viewport = viewport.with_icon(eframe::egui::IconData {
            rgba: rgba.into_raw(),
            width: 256,
            height: 256,
        });
    }

    let options = build_viewer_native_options(viewport);

    // Remove stale eframe storage (app.ron) — eframe restores persisted
    // window state before with_visible(false) takes effect, causing flicker.
    if let Some(mut p) = dirs::data_dir() {
        p.push("mtt-file-manager-pdf-viewer");
        p.push("data");
        p.push("app.ron");
        let _ = std::fs::remove_file(&p);
    }

    let dark_mode = is_saved_theme_dark();

    crate::viewer_runtime::run_viewer_native(
        &rust_i18n::t!("pdfviewer.title"),
        options,
        Box::new(move |cc| {
            cc.egui_ctx.options_mut(|options| {
                options.input_options.line_scroll_speed = PDF_VIEWER_LINE_SCROLL_SPEED;
            });
            // Toolbar icons draw from the "icons" family before the system
            // fonts finish loading in the background.
            cc.egui_ctx
                .set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
            crate::viewer_runtime::apply_saved_icon_style(&cc.egui_ctx);

            match viewer_app::PdfViewerApp::new(path, dark_mode) {
                Ok(app) => Ok(Box::new(app)),
                Err(e) => {
                    log::error!("[PDF-VIEWER] failed to open PDF: {}", e);
                    Ok(Box::new(viewer_app::ErrorApp { message: e }))
                }
            }
        }),
    )
}

/// No-op — WebView2 warmup is no longer needed.
pub fn warmup() {}

/// Show an error message in a minimal eframe window and exit.
fn show_error_window(message: &str) -> eframe::Result<()> {
    let msg = message.to_string();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(rust_i18n::t!("pdfviewer.title_error").to_string())
            .with_inner_size([500.0, 200.0]),
        persist_window: false,
        ..Default::default()
    };
    crate::viewer_runtime::run_viewer_native(
        &rust_i18n::t!("pdfviewer.app_error"),
        options,
        Box::new(move |_cc| Ok(Box::new(viewer_app::ErrorApp { message: msg }))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_prefixes_are_rejected_before_file_access() {
        for prefix in [r"\\", "//", r"\/", r"/\"] {
            let path = format!(r"{prefix}server\share\file.pdf");
            assert!(validate_pdf_path_syntax(Path::new(&path)).is_err());
        }
        assert!(validate_pdf_path_syntax(Path::new(r"C:\Folder\file.pdf")).is_ok());
    }

    #[test]
    fn size_limit_applies_to_the_open_handle_even_after_a_valid_path_check() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.pdf");
        let file = std::fs::File::create_new(&path).unwrap();
        validate_pdf_path(&path).unwrap();
        file.set_len(MAX_PDF_FILE_SIZE).unwrap();
        validate_pdf_metadata(&path, file.metadata()).unwrap();
        file.set_len(MAX_PDF_FILE_SIZE + 1).unwrap();
        assert!(validate_pdf_metadata(&path, file.metadata()).is_err());
        assert!(validate_pdf_path(&path).is_err());
    }
}
