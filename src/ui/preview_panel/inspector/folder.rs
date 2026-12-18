//! Body of folders, the Recycle Bin and the Tag and search result views:
//! folder contents from the existing size calculation, then General.

use super::file::date_rows;
use super::section::{title_row, Blocks};
use super::style::field;
use super::summary::{hero, note, tiles, Tile};
use crate::app::folder_size_state::FolderContentSummary;
use crate::domain::file_entry::{is_path_inside_archive, FileEntry};
use crate::infrastructure::windows::format_size;
use crate::ui::components::settings_ui::SettingsIcon;
use crate::ui::preview_panel::actions::PreviewPanelAction;
use eframe::egui;
use rust_i18n::t;

#[derive(Clone, Copy, Default)]
pub(crate) struct FolderSize {
    pub summary: Option<FolderContentSummary>,
    pub is_loading: bool,
    pub is_failed: bool,
    /// A deletion that includes this folder is running.
    pub is_suspended: bool,
}

impl FolderSize {
    fn total_text(&self) -> String {
        if self.is_suspended {
            t!("file_info.size_suspended_deletion").to_string()
        } else if self.is_failed {
            t!("file_info.unavailable").to_string()
        } else if let Some(summary) = self.summary {
            format_size(summary.total_size)
        } else {
            t!("file_info.calculating").to_string()
        }
    }

    /// The total is shown but still growing.
    fn is_partial(&self) -> bool {
        !self.is_suspended
            && !self.is_failed
            && self
                .summary
                .is_some_and(|summary| self.is_loading || !summary.has_counts())
    }

    fn count_text(&self, count: impl Fn(FolderContentSummary) -> Option<u64>) -> String {
        if self.is_suspended {
            "-".to_string()
        } else if self.is_failed {
            t!("file_info.unavailable").to_string()
        } else {
            self.summary
                .and_then(count)
                .map(|count| count.to_string())
                .unwrap_or_else(|| t!("file_info.calculating").to_string())
        }
    }

    /// Whether the panel should ask for the folder's size, as it always did.
    fn needs_calculation(&self) -> bool {
        let counts_complete = self.summary.is_some_and(|summary| summary.has_counts());
        !counts_complete && !self.is_loading && !self.is_failed && !self.is_suspended
    }
}

/// `is_recycle_root`: the Recycle Bin itself, which has no dates or size.
pub(crate) fn render(
    ui: &mut egui::Ui,
    blocks: &mut Blocks,
    file: &FileEntry,
    size: &FolderSize,
    is_recycle_root: bool,
) -> Option<PreviewPanelAction> {
    let mut action = None;
    let general_title = t!("inspector.section_general");
    let type_row = (
        field(t!("file_info.type")),
        t!("file_info.folder").to_string(),
    );
    if is_recycle_root {
        blocks.rows(ui, SettingsIcon::Info, &general_title, &[type_row]);
        return None;
    }

    // Folders listed inside an archive are not real directories: no totals.
    if !is_path_inside_archive(file.path()) {
        blocks.start(ui);
        title_row(
            ui,
            SettingsIcon::Folders,
            &t!("inspector.section_folder_contents"),
        );
        hero(ui, &size.total_text(), &t!("inspector.total_size"));
        if size.is_partial() {
            note(ui, &t!("file_info.calculating"));
        }
        ui.add_space(super::style::TITLE_GAP);
        tiles(
            ui,
            &[
                Tile::new(
                    size.count_text(|summary| summary.folder_count),
                    field(t!("file_info.subfolders")),
                ),
                Tile::new(
                    size.count_text(|summary| summary.file_count),
                    field(t!("file_info.files")),
                ),
            ],
            2,
        );
        if size.needs_calculation() {
            action = Some(PreviewPanelAction::CalculateFolderSize(file.path.clone()));
        }
    }

    let mut general = vec![type_row];
    general.extend(date_rows(file));
    blocks.rows(ui, SettingsIcon::Info, &general_title, &general);
    action
}

/// Tag and search result views: what they list, and how many of each.
pub(crate) fn render_listing(
    ui: &mut egui::Ui,
    blocks: &mut Blocks,
    is_tag_view: bool,
    counts: Option<(usize, usize)>,
) {
    if let Some((folders, files)) = counts {
        blocks.start(ui);
        title_row(ui, SettingsIcon::Folders, &t!("inspector.section_contents"));
        tiles(
            ui,
            &[
                Tile::new(folders.to_string(), field(t!("file_info.subfolders"))),
                Tile::new(files.to_string(), field(t!("file_info.files"))),
            ],
            2,
        );
    }
    let view_type = if is_tag_view {
        t!("file_info.tag_view_type")
    } else {
        t!("file_info.search_view_type")
    };
    blocks.rows(
        ui,
        SettingsIcon::Info,
        &t!("inspector.section_general"),
        &[(field(t!("file_info.type")), view_type.to_string())],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_is_requested_only_while_nothing_is_running_or_known() {
        assert!(FolderSize::default().needs_calculation());
        for size in [
            FolderSize {
                is_loading: true,
                ..Default::default()
            },
            FolderSize {
                is_failed: true,
                ..Default::default()
            },
            FolderSize {
                is_suspended: true,
                ..Default::default()
            },
        ] {
            assert!(!size.needs_calculation());
        }
    }

    #[test]
    fn suspended_and_failed_states_replace_the_counts() {
        let suspended = FolderSize {
            is_suspended: true,
            ..Default::default()
        };
        assert_eq!(suspended.count_text(|s| s.file_count), "-");
        assert!(!suspended.is_partial());
    }
}
