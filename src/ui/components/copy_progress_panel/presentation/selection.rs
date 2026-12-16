//! Selection rows use the operation snapshot, independent of the file view's scroll.
use super::super::{display_paths, result};
use super::{icon, Icon};
use crate::app::copy_panel_state::selection::{Item, Items, Snapshot};
use crate::domain::file_entry::{FileEntry, IconSize};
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
}

impl<'a> Selection<'a> {
    pub fn new(snapshot: Option<&'a Snapshot>, visible: &'a [&'a FileEntry]) -> Self {
        // Read the snapshot once per frame. A large selection becomes ready as
        // a unit, even if the background lookup finishes while painting a row.
        Self {
            items: snapshot.and_then(Snapshot::items),
            visible,
        }
    }

    pub fn known_type(self, path: &Path) -> Option<bool> {
        // A conflict or a currently processed child can be outside the selection.
        self.items
            .and_then(|items| items.get(path))
            .map(|item| item.is_dir)
            .or_else(|| {
                self.visible
                    .iter()
                    .find(|entry| entry.path == path)
                    .map(|entry| Item::from(*entry).is_dir)
            })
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
                    let item = selection.items.and_then(|items| items.get(path));
                    item_icon(ui, path, item.map(|item| item.is_dir));
                    let value = display_paths::text(&path.to_string_lossy());
                    let name = path
                        .file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let size = item.and_then(|item| item.size);
                        ui.weak(size.map(result::amount).unwrap_or_else(|| "—".into()));
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            if full {
                                ui.add(egui::Label::new(value).truncate());
                            } else {
                                ui.add(super::filename_label(name)).on_hover_text(value);
                            }
                        });
                    });
                });
            }
        });
}
