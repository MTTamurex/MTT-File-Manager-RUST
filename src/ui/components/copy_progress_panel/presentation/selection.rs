//! Selection rows use the operation snapshot, independent of the file view's scroll.
use super::super::{display_paths, result};
use super::{icon, Icon};
use crate::app::copy_panel_state::selection::{Item, Items, Snapshot};
use crate::app::folder_size_state::FolderSizeState;
use crate::domain::file_entry::{FileEntry, IconSize};
use crate::infrastructure::windows::format_size;
use crate::ui::{icon_pack, theme};
use eframe::egui::{self, Ui};
use std::path::{Path, PathBuf};

pub(in crate::ui::components) fn visible_entries<'a>(
    entries: &'a [FileEntry],
    range: Option<(usize, usize)>,
    grouped: Option<&[(usize, PathBuf)]>,
) -> Vec<&'a FileEntry> {
    if let Some(rows) = grouped {
        // Bounds of a sparse group can span the entire listing. Validate the
        // captured path too, in case a refresh reordered the rows this frame.
        return rows
            .iter()
            .filter_map(|(index, path)| entries.get(*index).filter(|entry| &entry.path == path))
            .collect();
    }
    range
        .and_then(|(start, end)| entries.get(start..end.saturating_add(1).min(entries.len())))
        .unwrap_or_default()
        .iter()
        .collect()
}

#[derive(Clone, Copy, Default)]
pub(in crate::ui::components) struct Selection<'a> {
    items: Option<&'a Items>,
    visible: &'a [&'a FileEntry],
    folder_sizes: Option<&'a FolderSizeState>,
    delete_confirmation: bool,
}

impl<'a> Selection<'a> {
    pub fn from_listing(visible: &'a [&'a FileEntry], folder_sizes: &'a FolderSizeState) -> Self {
        Self {
            visible,
            folder_sizes: Some(folder_sizes),
            ..Self::default()
        }
    }

    pub fn with_snapshot(mut self, snapshot: Option<&'a Snapshot>) -> Self {
        // Read the snapshot once per frame. A large selection becomes ready as
        // a unit, even if the background lookup finishes while painting a row.
        self.items = snapshot.and_then(Snapshot::items);
        self
    }

    pub fn for_delete_confirmation(mut self) -> Self {
        self.delete_confirmation = true;
        self
    }

    fn size_label(self, path: &Path, item: Item) -> Option<String> {
        if !self.delete_confirmation {
            return item.size.map(result::amount);
        }
        // Resolve only rendered folders, including totals completed while
        // the prompt is open. File and archive sizes belong to the snapshot.
        let size = if item.is_dir {
            self.folder_sizes?.completed_folder_size(path)
        } else {
            item.size
        };
        size.map(format_size)
    }

    pub(super) fn row(self, ui: &mut Ui, path: &Path, full: bool) {
        let item = self.items.and_then(|items| items.get(path)).copied();
        let item = match item {
            None if self.delete_confirmation => self.visible_item(path),
            _ => item,
        };
        item_icon(ui, path, item.map(|item| item.is_dir));
        let value = display_paths::text(&path.to_string_lossy());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let size = item.and_then(|item| self.size_label(path, item));
            ui.weak(size.unwrap_or_else(|| "—".into()));
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if full {
                    ui.add(egui::Label::new(value).truncate());
                } else {
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy();
                    ui.add(super::filename_label(name)).on_hover_text(value);
                }
            });
        });
    }

    fn visible_item(self, path: &Path) -> Option<Item> {
        self.visible
            .iter()
            .find(|entry| entry.path == path)
            .map(|entry| Item::from(*entry))
    }

    pub fn known_type(self, path: &Path) -> Option<bool> {
        // A conflict or a currently processed child can be outside the selection.
        self.items
            .and_then(|items| items.get(path))
            .copied()
            .or_else(|| self.visible_item(path))
            .map(|item| item.is_dir)
    }
}

pub(super) fn item_icon(ui: &mut Ui, path: &Path, is_dir: Option<bool>) {
    if let Some(tex) =
        is_dir.and_then(|dir| icon_pack::file_texture(ui.ctx(), path, dir, IconSize::Small))
    {
        ui.image((tex.id(), egui::Vec2::splat(16.)));
    } else {
        let fallback = match is_dir {
            None => Icon::Layers,
            Some(true) => Icon::Folder,
            Some(false) => Icon::File,
        };
        icon(ui, fallback, 16., theme::settings_colors(ui.ctx()).icon);
    }
}

pub(super) fn items(ui: &mut Ui, paths: &[PathBuf], full: bool, selection: Selection<'_>) {
    let row = ui.text_style_height(&egui::TextStyle::Body).ceil().max(22.);
    let height = 5. * row + 4. * ui.spacing().item_spacing.y;
    egui::ScrollArea::vertical()
        .id_salt("selected_paths")
        .max_height(height.min(ui.ctx().viewport_rect().height() * 0.32))
        .min_scrolled_height(row)
        .auto_shrink([false, true])
        .show_rows(ui, row, paths.len(), |ui, range| {
            for path in &paths[range] {
                ui.horizontal(|ui| {
                    ui.set_height(row);
                    selection.row(ui, path, full);
                });
            }
        });
}
