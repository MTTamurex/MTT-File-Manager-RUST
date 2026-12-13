rust_i18n::i18n!("locales", fallback = "pt-BR");

pub mod app; // NEW - Application state and initialization
pub mod application;
pub mod disk_analyzer;
mod document_viewer;
pub mod docx_viewer;
pub mod domain;
pub mod embedded_assets; // Embedded resources for portable executable
pub mod gpu_backend;
pub mod image_viewer;
pub mod infrastructure;
pub mod pdf_viewer;
pub mod tabs;
pub mod text_viewer;
pub mod ui;
pub mod video_player;
pub mod viewer_processes;
pub mod viewer_runtime;
pub mod workers;
pub mod xlsx_viewer;

// Re-export main app struct for easy access
pub use app::state::ImageViewerApp;
pub use infrastructure::threading::spawn_named;
