use crate::app::operations::tag_ops::tag_view_title;
use crate::domain::special_paths::{tag_id_from_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};
use crate::infrastructure::onedrive::special_folder_display_name;
use rust_i18n::t;
use std::path::Path;

pub(crate) fn paint_accent(
    ui: &eframe::egui::Ui,
    rect: eframe::egui::Rect,
    color: Option<[u8; 3]>,
) {
    use eframe::egui::{pos2, Color32, Rect};
    if let Some([r, g, b]) = color {
        let stripe = Rect::from_min_max(
            pos2(rect.left() + 8.0, rect.top() + 1.0),
            pos2(rect.right() - 8.0, rect.top() + 4.0),
        );
        ui.painter()
            .rect_filled(stripe, 1.5, Color32::from_rgb(r, g, b));
    }
}

pub(super) fn display_title_for_tab_path(
    path: &str,
    fallback_title: &str,
    tag_definitions: &rustc_hash::FxHashMap<i64, crate::domain::file_tag::FileTag>,
) -> String {
    if path == COMPUTER_VIEW_ID {
        t!("nav.computer").to_string()
    } else if path == RECYCLE_BIN_VIEW_ID {
        t!("nav.recycle_bin").to_string()
    } else if let Some(tag_id) = tag_id_from_view_path(path) {
        tag_view_title(tag_id, tag_definitions)
    } else {
        special_folder_display_name(Path::new(path)).unwrap_or_else(|| fallback_title.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::display_title_for_tab_path;
    use crate::domain::file_tag::{FileTag, TagColor};
    use crate::domain::special_paths::tag_view_path;
    use crate::tabs::TabManager;
    use rustc_hash::FxHashMap;

    fn definitions() -> FxHashMap<i64, FileTag> {
        let mut definitions = FxHashMap::default();
        definitions.insert(
            2,
            FileTag {
                id: 2,
                name: "Movies".to_string(),
                color: TagColor::Blue,
                position: 0,
                parent_id: None,
            },
        );
        definitions
    }

    #[test]
    fn background_tag_tab_displays_the_tag_name_without_activation() {
        let mut manager = TabManager::new();
        let index = manager
            .new_background_tab_at(&tag_view_path(2))
            .expect("tab cap not reached");
        let tab = &manager.tabs[index];

        let title = display_title_for_tab_path(&tab.path, &tab.title, &definitions());

        assert_eq!(tab.title, tag_view_path(2));
        assert_eq!(
            title,
            rust_i18n::t!("tags.filter_active", name = "Movies").to_string()
        );
    }

    #[test]
    fn missing_tag_definition_falls_back_to_the_id() {
        let title = display_title_for_tab_path(&tag_view_path(9), "::tag::9", &definitions());
        assert_eq!(
            title,
            rust_i18n::t!("tags.filter_active", name = "9").to_string()
        );
    }

    #[test]
    fn filesystem_paths_keep_the_fallback_title() {
        assert_eq!(
            display_title_for_tab_path(r"C:\Folder", "Folder", &definitions()),
            "Folder"
        );
    }
}
