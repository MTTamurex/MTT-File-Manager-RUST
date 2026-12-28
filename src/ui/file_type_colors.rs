//! Optional name colors by file type. Each category keeps theme-aware default
//! colors and extensions until the user customizes them.
use crate::app::disk_analysis_model::FileCategory;
use crate::domain::file_entry::FileEntry;
use eframe::egui::{self, Color32};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Stores whether the option is on, kept apart from the categories.
pub(crate) const PREFERENCE_KEY: &str = "file_type_colors_enabled";
pub(crate) const COLORS_PREFERENCE_KEY: &str = "file_type_colors";

/// Categories offered for coloring, in matching order: an extension listed
/// in two categories takes the first one's color.
pub(crate) const CATEGORIES: [FileCategory; 7] = [
    FileCategory::Video,
    FileCategory::Images,
    FileCategory::Audio,
    FileCategory::Archives,
    FileCategory::Code,
    FileCategory::Documents,
    FileCategory::System,
];

/// One category's overrides; `None` keeps the default.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct CategoryPreference {
    pub color: Option<[u8; 3]>,
    pub extensions: Option<Vec<String>>,
}

impl CategoryPreference {
    pub(crate) fn is_customized(&self) -> bool {
        self.color.is_some() || self.extensions.is_some()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct FileTypeColors {
    #[serde(skip)]
    pub enabled: bool,
    /// Customized categories by stable key; defaults are not stored.
    categories: BTreeMap<String, CategoryPreference>,
}

fn category_key(category: FileCategory) -> &'static str {
    match category {
        FileCategory::Video => "video",
        FileCategory::Images => "images",
        FileCategory::Audio => "audio",
        FileCategory::Archives => "archives",
        FileCategory::Code => "code",
        FileCategory::Documents => "documents",
        FileCategory::System => "system",
        FileCategory::Other => "other",
    }
}

impl FileTypeColors {
    pub(crate) fn load(enabled: Option<&str>, colors: Option<&str>) -> Self {
        let mut preferences: Self = colors
            .and_then(|value| serde_json::from_str(value).ok())
            .unwrap_or_default();
        preferences.enabled = enabled == Some("true");
        preferences
    }

    /// The categories as JSON; `enabled` is saved under its own key.
    pub(crate) fn serialize_colors(&self) -> String {
        serde_json::to_string(self).expect("file type colors are JSON serializable")
    }

    pub(crate) fn category(&self, category: FileCategory) -> CategoryPreference {
        self.categories
            .get(category_key(category))
            .cloned()
            .unwrap_or_default()
    }

    fn update(&mut self, category: FileCategory, change: impl FnOnce(&mut CategoryPreference)) {
        let key = category_key(category);
        let entry = self.categories.entry(key.to_owned()).or_default();
        change(entry);
        if !entry.is_customized() {
            self.categories.remove(key);
        }
    }

    pub(crate) fn set_color(&mut self, category: FileCategory, rgb: [u8; 3]) {
        self.update(category, |entry| entry.color = Some(rgb));
    }

    /// A list equal to the defaults is stored as the default.
    pub(crate) fn set_extensions(&mut self, category: FileCategory, extensions: Vec<String>) {
        let is_default = extensions
            .iter()
            .map(String::as_str)
            .eq(category.default_extensions().iter().copied());
        self.update(category, |entry| {
            entry.extensions = (!is_default).then_some(extensions);
        });
    }

    pub(crate) fn restore_default(&mut self, category: FileCategory) {
        self.categories.remove(category_key(category));
    }

    pub(crate) fn has_customizations(&self) -> bool {
        !self.categories.is_empty()
    }

    /// Restores every category's color and extensions; `enabled` is kept.
    pub(crate) fn restore_all_defaults(&mut self) {
        self.categories.clear();
    }

    pub(crate) fn extensions(&self, category: FileCategory) -> Vec<String> {
        self.category(category).extensions.unwrap_or_else(|| {
            category
                .default_extensions()
                .iter()
                .map(|ext| (*ext).to_owned())
                .collect()
        })
    }

    pub(crate) fn color(&self, category: FileCategory, dark: bool) -> Color32 {
        let [r, g, b] = self
            .category(category)
            .color
            .unwrap_or_else(|| default_color(category, dark));
        Color32::from_rgb(r, g, b)
    }
}

fn default_color(category: FileCategory, dark: bool) -> [u8; 3] {
    match (category, dark) {
        (FileCategory::Video, true) => [200, 145, 245],
        (FileCategory::Video, false) => [125, 55, 180],
        (FileCategory::Images, true) => [240, 150, 195],
        (FileCategory::Images, false) => [175, 45, 110],
        (FileCategory::Audio, true) => [240, 190, 90],
        (FileCategory::Audio, false) => [155, 95, 0],
        (FileCategory::Archives, true) => [235, 120, 110],
        (FileCategory::Archives, false) => [175, 45, 40],
        (FileCategory::Code, true) => [100, 205, 215],
        (FileCategory::Code, false) => [0, 120, 135],
        (FileCategory::Documents, true) => [145, 185, 250],
        (FileCategory::Documents, false) => [35, 90, 180],
        (FileCategory::System, true) => [140, 210, 120],
        (FileCategory::System, false) => [40, 130, 40],
        (FileCategory::Other, true) => [170, 170, 170],
        (FileCategory::Other, false) => [100, 100, 100],
    }
}

/// Splits on commas, semicolons and spaces, drops leading `*` and `.`,
/// lowercases and removes duplicates while keeping the order.
pub(crate) fn parse_extensions(text: &str) -> Vec<String> {
    let mut extensions: Vec<String> = Vec::new();
    for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let ext = part
            .trim_start_matches('*')
            .trim_start_matches('.')
            .to_lowercase();
        if !ext.is_empty() && !extensions.contains(&ext) {
            extensions.push(ext);
        }
    }
    extensions
}

pub(crate) fn format_extensions(extensions: &[String]) -> String {
    extensions.join(", ")
}

/// Preferences with their extension lookup built once per change.
struct Resolved {
    preferences: FileTypeColors,
    by_extension: HashMap<String, FileCategory>,
}

impl Resolved {
    fn new(preferences: FileTypeColors) -> Self {
        let mut by_extension = HashMap::new();
        for category in CATEGORIES {
            for ext in preferences.extensions(category) {
                by_extension.entry(ext).or_insert(category);
            }
        }
        Self {
            preferences,
            by_extension,
        }
    }

    /// Folders keep the default color; archives are colored like files.
    fn category(&self, item: &FileEntry) -> Option<FileCategory> {
        if item.is_dir && !item.is_archive() {
            return None;
        }
        let (_, ext) = item.name.rsplit_once('.')?;
        self.by_extension.get(&ext.to_lowercase()).copied()
    }
}

pub(crate) fn remember(ctx: &egui::Context, preferences: &FileTypeColors) {
    let resolved = Arc::new(Resolved::new(preferences.clone()));
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(PREFERENCE_KEY), resolved));
    ctx.request_repaint();
}

/// The name color for a file of a colored type, or `default` when the option
/// is off, the item is a folder or its type is not listed.
pub(crate) fn name_color(ctx: &egui::Context, item: &FileEntry, default: Color32) -> Color32 {
    let Some(resolved) =
        ctx.data(|data| data.get_temp::<Arc<Resolved>>(egui::Id::new(PREFERENCE_KEY)))
    else {
        return default;
    };
    if !resolved.preferences.enabled {
        return default;
    }
    let mut category = resolved.category(item);
    // Explicit extension overrides keep their configured precedence.
    if category == Some(FileCategory::Video)
        && crate::infrastructure::windows::mpeg_ts::has_ts_extension(&item.path)
        && resolved
            .preferences
            .category(FileCategory::Video)
            .extensions
            .is_none()
    {
        use crate::ui::preview_panel::ts_preview::{self, Status};
        category = match ts_preview::for_path(ctx, &item.path) {
            Some(Status::Video) => Some(FileCategory::Video),
            Some(Status::Text) => Some(FileCategory::Code),
            _ => None,
        };
    }
    category.map_or(default, |category| {
        resolved
            .preferences
            .color(category, ctx.global_style().visuals.dark_mode)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn entry(name: &str, is_dir: bool) -> FileEntry {
        FileEntry::from_path(PathBuf::from(format!("C:\\Folder\\{name}")), is_dir)
    }

    #[test]
    fn ts_name_color_uses_content_and_preserves_extension_overrides() {
        use crate::ui::preview_panel::ts_preview::{self, Status};
        let ctx = egui::Context::default();
        let file = entry("file.TS", false);
        let mut prefs = FileTypeColors::load(Some("true"), None);
        prefs.set_color(FileCategory::Code, [0, 255, 0]);
        prefs.set_color(FileCategory::Video, [255, 0, 0]);
        remember(&ctx, &prefs);
        let color = || name_color(&ctx, &file, Color32::WHITE);
        assert_eq!(color(), Color32::WHITE);
        ts_preview::set_status(&ctx, &file, Status::Video);
        assert_eq!(color(), Color32::RED);
        ts_preview::set_status(&ctx, &file, Status::Text);
        assert_eq!(color(), Color32::GREEN);
        prefs.set_extensions(FileCategory::Video, vec!["ts".to_owned()]);
        remember(&ctx, &prefs);
        assert_eq!(color(), Color32::RED);
    }

    #[test]
    fn preference_defaults_to_off_with_default_extensions() {
        let preferences = FileTypeColors::load(None, None);
        assert_eq!(preferences, FileTypeColors::default());
        assert!(FileTypeColors::load(Some("true"), None).enabled);
        assert!(preferences
            .extensions(FileCategory::Video)
            .contains(&"mkv".to_owned()));
        assert_eq!(
            FileTypeColors::load(Some("true"), Some("invalid")),
            FileTypeColors {
                enabled: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn customizations_round_trip_and_restore() {
        let mut preferences = FileTypeColors {
            enabled: true,
            ..Default::default()
        };
        preferences.set_color(FileCategory::Code, [10, 20, 30]);
        preferences.set_extensions(FileCategory::Documents, vec!["log".to_owned()]);
        let loaded = FileTypeColors::load(Some("true"), Some(&preferences.serialize_colors()));
        assert_eq!(loaded, preferences);
        assert_eq!(
            loaded.color(FileCategory::Code, true),
            Color32::from_rgb(10, 20, 30)
        );
        assert_eq!(loaded.extensions(FileCategory::Documents), ["log"]);

        preferences.restore_default(FileCategory::Code);
        assert!(!preferences.category(FileCategory::Code).is_customized());
        let defaults = preferences.extensions(FileCategory::Archives);
        preferences.set_extensions(FileCategory::Archives, defaults);
        assert!(!preferences.category(FileCategory::Archives).is_customized());

        assert!(preferences.has_customizations());
        preferences.restore_all_defaults();
        assert!(!preferences.has_customizations());
        assert!(preferences.enabled);
        assert_eq!(
            preferences.extensions(FileCategory::Documents),
            FileCategory::Documents.default_extensions()
        );
    }

    #[test]
    fn extensions_are_normalized() {
        assert_eq!(
            parse_extensions("*.MP4, .mkv;avi  mkv,,"),
            ["mp4", "mkv", "avi"]
        );
        assert!(parse_extensions(" , ; ").is_empty());
    }

    #[test]
    fn folders_are_not_colored_but_archives_and_files_are() {
        let resolved = Resolved::new(FileTypeColors::default());
        assert_eq!(
            resolved.category(&entry("Clip.MKV", false)),
            Some(FileCategory::Video)
        );
        assert_eq!(
            resolved.category(&entry("Pack.zip", true)),
            Some(FileCategory::Archives)
        );
        assert_eq!(resolved.category(&entry("Folder.mkv", true)), None);
        assert_eq!(resolved.category(&entry("README", false)), None);
    }

    #[test]
    fn custom_extensions_replace_defaults_and_first_category_wins() {
        let mut preferences = FileTypeColors::default();
        preferences.set_extensions(FileCategory::Video, vec!["log".to_owned()]);
        preferences.set_extensions(
            FileCategory::Documents,
            vec!["log".to_owned(), "mkv".to_owned()],
        );
        let resolved = Resolved::new(preferences);
        assert_eq!(
            resolved.category(&entry("file.log", false)),
            Some(FileCategory::Video)
        );
        assert_eq!(
            resolved.category(&entry("file.mkv", false)),
            Some(FileCategory::Documents)
        );
        assert_eq!(resolved.category(&entry("file.mp4", false)), None);
    }
}
