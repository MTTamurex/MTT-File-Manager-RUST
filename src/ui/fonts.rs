//! Windows system-font loading shared by the main window and the standalone
//! viewer subprocesses.
//!
//! egui's bundled fonts only cover Latin/Cyrillic, so CJK text (and CJK file
//! names) render as tofu boxes unless the system fonts are loaded explicitly.
//! Windows Explorer relies on OS font fallback; egui does not.

use eframe::egui;
use std::sync::OnceLock;

mod catalog;
pub(crate) mod layout;
#[cfg(windows)]
mod registry;
pub(crate) mod selection;
pub(crate) mod sizing;

/// Slightly strengthen partially covered pixels on light backgrounds. This
/// changes edge coverage, not glyph size or layout; keep dark-mode compensation.
pub(crate) fn apply_text_contrast(ctx: &egui::Context) {
    ctx.global_style_mut(|style| {
        style.visuals.text_options.color_transfer_function = if style.visuals.dark_mode {
            egui::epaint::FontColorTransferFunction::DARK_MODE_DEFAULT
        } else {
            egui::epaint::FontColorTransferFunction::Gamma(0.85)
        };
    });
}

fn hinted_font(data: Vec<u8>, index: u32) -> egui::FontData {
    with_hinting(egui::FontData::from_owned(data), index)
}

fn with_hinting(data: egui::FontData, index: u32) -> egui::FontData {
    let mut font = data.tweak(egui::FontTweak {
        hinting: Some(true),
        hinting_target: egui::epaint::text::HintingTarget::Smooth(
            egui::epaint::text::SmoothHinting {
                light: false,
                symmetric_rendering: false,
                preserve_linear_metrics: false,
            },
        ),
        subpixel_binning: Some(false),
        ..Default::default()
    });
    font.index = index;
    font
}

enum FontBytes {
    #[cfg(windows)]
    Mapped {
        view: memmap2::Mmap,
        _file: std::fs::File,
    },
    Owned(Vec<u8>),
}

impl FontBytes {
    fn load(path: &std::path::Path) -> Option<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};

            if let Ok(file) = std::fs::File::options()
                .read(true)
                .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
                .open(path)
            {
                // SAFETY: only fixed Windows fallback fonts are mapped. Keep the
                // handle denying writes for the view's lifetime. Replacing the
                // file by rename leaves the original mapped file intact.
                if let Ok(view) = unsafe { memmap2::Mmap::map(&file) } {
                    return Some(Self::Mapped { view, _file: file });
                }
            }
        }
        std::fs::read(path).ok().map(Self::Owned)
    }

    fn as_slice(&self) -> &[u8] {
        match self {
            #[cfg(windows)]
            Self::Mapped { view, .. } => view,
            Self::Owned(bytes) => bytes,
        }
    }
}

// Scaling creates independent FontData aliases, and epaint clones each face
// again when building its blobs. Borrow one immutable buffer per fixed fallback
// in the manager. Never retain user-selected fonts or previews in these slots.
struct Fallback {
    key: &'static str,
    file: &'static str,
    bytes: OnceLock<Option<FontBytes>>,
}

impl Fallback {
    const fn new(key: &'static str, file: &'static str) -> Self {
        Self {
            key,
            file,
            bytes: OnceLock::new(),
        }
    }

    fn shared(&'static self, dir: &std::path::Path) -> Option<egui::FontData> {
        let bytes = self
            .bytes
            .get_or_init(|| FontBytes::load(&dir.join(self.file)));
        let data = egui::FontData::from_static(bytes.as_ref()?.as_slice());
        Some(with_hinting(data, 0))
    }
}

static SYSTEM_FONTS: [Fallback; 7] = [
    Fallback::new("segoe_ui", "segoeui.ttf"),
    Fallback::new("segoe_ui_symbol", "seguisym.ttf"),
    Fallback::new("ms_yahei", "msyh.ttc"),
    Fallback::new("ms_jhenghei", "msjh.ttc"),
    Fallback::new("yu_gothic", "YuGothR.ttc"),
    Fallback::new("ms_gothic", "msgothic.ttc"),
    Fallback::new("malgun", "malgun.ttf"),
];

/// Add one small startup fallback only for Chinese UI locales. The asynchronous
/// loader still replaces this with the full system font catalog.
pub(crate) fn install_startup_chinese_font(fonts: &mut egui::FontDefinitions, language: &str) {
    if !language
        .split('-')
        .next()
        .is_some_and(|language| language.eq_ignore_ascii_case("zh"))
    {
        return;
    }
    let Some(fonts_dir) = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .map(|windows_dir| windows_dir.join("Fonts"))
    else {
        return;
    };
    let Some(data) = SYSTEM_FONTS
        .iter()
        .find(|face| face.key == "ms_yahei")
        .and_then(|face| face.shared(&fonts_dir))
    else {
        return;
    };

    let key = "startup_chinese_fallback".to_owned();
    fonts
        .font_data
        .insert(key.clone(), std::sync::Arc::new(data));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        if let Some(fallbacks) = fonts.families.get_mut(&family) {
            if !fallbacks.contains(&key) {
                fallbacks.push(key.clone());
            }
        }
    }
}

/// Loads the Windows system fonts into `fonts` and registers them as fallbacks
/// in the proportional and monospace families.
///
/// Adds Segoe UI / Segoe UI Symbol plus one font per major CJK locale, so
/// Simplified Chinese, Traditional Chinese, Japanese, and Korean render.
/// Best-effort: missing files are skipped, and `fonts` is left untouched when
/// the Windows font directory cannot be resolved.
pub fn install_system_fonts(fonts: &mut egui::FontDefinitions) {
    install_fallbacks(fonts, false);
}

pub(crate) fn install_manager_fonts(fonts: &mut egui::FontDefinitions) {
    install_fallbacks(fonts, true);
}

fn install_fallbacks(fonts: &mut egui::FontDefinitions, shared: bool) {
    let Some(fonts_dir) = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .map(|windows_dir| windows_dir.join("Fonts"))
    else {
        return;
    };

    let mut loaded: Vec<String> = Vec::new();
    for face in &SYSTEM_FONTS {
        if face.key == "ms_gothic" && loaded.iter().any(|name| name == "yu_gothic") {
            continue;
        }
        let font = if shared {
            face.shared(&fonts_dir)
        } else {
            std::fs::read(fonts_dir.join(face.file))
                .ok()
                .map(|data| hinted_font(data, 0))
        };
        if let Some(font) = font {
            fonts
                .font_data
                .insert(face.key.to_owned(), std::sync::Arc::new(font));
            loaded.push(face.key.to_owned());
        }
    }

    if loaded.is_empty() {
        return;
    }

    if let Some(proportional) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        if loaded.iter().any(|name| name == "segoe_ui") {
            proportional.insert(0, "segoe_ui".to_owned());
        }
        proportional.extend(
            loaded
                .iter()
                .filter(|name| name.as_str() != "segoe_ui")
                .cloned(),
        );
    }

    if let Some(monospace) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        monospace.extend(loaded.clone());
    }
}
