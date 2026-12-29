//! Keep aspect ratios after textures leave the LRU. Only the viewport and
//! adjacent rows consult the thumbnail caches; the layout never opens files.
use super::{Gallery, GridLayout, GroupKey, GroupProjection, Sizing};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::ui::cache::FxHashSet;
use crate::ui::views::vertical_scroll::VerticalScroll;
use eframe::egui;
use std::sync::{Arc, Weak};

mod hints;
mod memory;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq)]
struct Listing {
    generation: usize,
    count: usize,
    thumbnails: bool,
    previews: bool,
    folder_ratio: f32,
}

#[derive(Clone, Default)]
struct Cache {
    listing: Option<Listing>,
    projection: Weak<GroupProjection>,
    collapsed: FxHashSet<GroupKey>,
    sizing: Option<Sizing>,
    ratios: Vec<f32>,
    hints: hints::Hints,
    gallery: Arc<Gallery>,
}

fn aspect([w, h]: [usize; 2]) -> f32 {
    w.max(1) as f32 / h.max(1) as f32
}

impl Cache {
    fn project(
        &mut self,
        listing: Listing,
        items: &[FileEntry],
        projection: &Arc<GroupProjection>,
        collapsed: &FxHashSet<GroupKey>,
    ) -> bool {
        // Filtering or sorting rebuilds the projection even when the filtered
        // count is unchanged. A sync badge update alone preserves item order.
        let reset =
            self.listing != Some(listing) || self.projection.as_ptr() != Arc::as_ptr(projection);
        if reset {
            self.listing = Some(listing);
            self.projection = Arc::downgrade(projection);
            self.hints = hints::Hints::new(if listing.thumbnails { listing.count } else { 0 });
            self.ratios = items
                .iter()
                .map(|item| {
                    if item.is_dir && !item.is_archive() {
                        listing.folder_ratio
                    } else {
                        1.0
                    }
                })
                .collect();
        }
        if !reset && self.collapsed == *collapsed {
            return false;
        }
        self.collapsed.clone_from(collapsed);
        self.gallery = Arc::new(Gallery::project(listing.count, projection, collapsed));
        self.sizing = None;
        true
    }

    fn refresh(
        &mut self,
        sizing: Sizing,
        scroll: f32,
        viewport: f32,
        mut lookup: impl FnMut(usize) -> Option<f32>,
    ) -> bool {
        let margin = sizing.margin(viewport);
        let positions = self
            .gallery
            .visible(scroll - margin, scroll + viewport + margin);
        let mut changed = positions.end..positions.end;
        for pos in positions {
            let index = self.gallery.index(pos);
            let Some(ratio) = self.hints.resolve(index, lookup(index)) else {
                continue;
            };
            // A bucket upgrade can round either dimension by one pixel.
            if (self.ratios[index] - ratio).abs() > 0.005 * ratio {
                self.ratios[index] = ratio;
                changed.start = changed.start.min(pos);
                changed.end = pos + 1;
            }
        }
        if changed.is_empty() {
            return false;
        }
        Arc::make_mut(&mut self.gallery).reflow(sizing, &self.ratios, changed);
        true
    }
}

impl Sizing {
    fn margin(self, viewport: f32) -> f32 {
        ((self.target + self.trim.y) * 2.0).max(viewport)
    }
}

#[derive(Clone, Copy)]
enum Anchor {
    Bottom,
    Item { position: usize, offset: f32 },
    Focus { position: usize, inset: f32 },
}

impl Anchor {
    fn capture(
        gallery: &Gallery,
        scroll: f32,
        viewport: f32,
        focus: Option<usize>,
    ) -> Option<Self> {
        // A keyboard reveal can finish before the thumbnails above it arrive.
        // Keep a fully visible focus in view without recalling offscreen items.
        if let Some(index) = focus {
            if let Some(position) = gallery
                .visible(scroll, scroll + viewport)
                .find(|&pos| gallery.index(pos) == index)
            {
                let rect = gallery.rects[position];
                if rect.top() >= scroll && rect.bottom() <= scroll + viewport {
                    return Some(Self::Focus {
                        position,
                        inset: rect.top() - scroll,
                    });
                }
            }
        }
        if scroll <= 0.0 {
            return None;
        }
        if scroll + viewport >= gallery.height - 0.5 {
            return Some(Self::Bottom);
        }
        let position = gallery.rects.partition_point(|r| r.bottom() <= scroll);
        let rect = gallery.rects.get(position)?;
        Some(Self::Item {
            position,
            offset: scroll - rect.top(),
        })
    }

    fn scroll(self, gallery: &Gallery, viewport: f32) -> f32 {
        let max = (gallery.height - viewport).max(0.0);
        match self {
            Self::Bottom => max,
            Self::Focus { position, inset } => {
                let rect = gallery.rects[position];
                let room = (viewport - rect.height()).max(0.0);
                (rect.top() - inset.min(room)).clamp(0.0, max)
            }
            Self::Item { position, offset } => {
                let rect = gallery.rects[position];
                (rect.top() + offset.min(rect.height() - 1.0)).clamp(0.0, max)
            }
        }
    }
}

impl Gallery {
    fn restore_anchor(
        &self,
        anchor: Option<Anchor>,
        scroll: &mut VerticalScroll,
        last_offset: &mut f32,
        old_y: f32,
        viewport: f32,
    ) {
        let shift = anchor.map_or(0.0, |a| a.scroll(self, viewport) - old_y);
        let shift = if shift.abs() > 0.01 { shift } else { 0.0 };
        *last_offset += shift;
        // Even a stationary anchor can have a shorter listing below it.
        scroll.shift(shift, (self.height - viewport).max(0.0));
    }

    pub(crate) fn prepare(
        ui: &egui::Ui,
        app: &mut ImageViewerApp,
        layout: GridLayout,
        collapsed: &FxHashSet<GroupKey>,
        skip_folder_media_reads: bool,
        scroll: &mut VerticalScroll,
    ) -> Option<Arc<Self>> {
        // The UI id separates the two file panels. Keep one listing per panel.
        let id = ui.id().with("grid_gallery");
        if !layout.is_gallery() {
            ui.data_mut(|data| data.remove::<Cache>(id));
            return None;
        }
        let mut cache = ui
            .data_mut(|data| data.remove_temp::<Cache>(id))
            .unwrap_or_default();
        let listing = Listing {
            generation: app.generation,
            count: app.items.len(),
            thumbnails: crate::ui::media_previews::thumbnails_enabled(ui.ctx()),
            previews: crate::ui::media_previews::folder_previews_enabled(ui.ctx())
                && !app.navigation_state.is_recycle_bin_view
                && !skip_folder_media_reads,
            folder_ratio: app
                .item_icon_loader
                .folder_icon()
                .map_or(1.0, |tex| aspect(tex.size())),
        };
        let sizing = Sizing::new(layout, ui.available_width());
        let regroup = cache.project(listing, &app.items, &app.group_projection, collapsed);
        let viewport = ui.available_height();
        let focus = match app.last_input {
            crate::app::state::LastInput::Keyboard => app.selected_item,
            _ => None,
        };
        if cache.sizing != Some(sizing) {
            let y = scroll.target();
            let anchor = if regroup {
                None
            } else {
                Anchor::capture(&cache.gallery, y, viewport, focus)
            };
            cache.sizing = Some(sizing);
            Arc::make_mut(&mut cache.gallery).arrange(sizing, &cache.ratios);
            cache
                .gallery
                .restore_anchor(anchor, scroll, &mut app.last_scroll_offset, y, viewport);
        }

        // Include a wheel jump in this frame's measurements, even when smooth
        // scrolling is off and there will be no interpolation frames.
        let max_scroll = (cache.gallery.height - viewport).max(0.0);
        scroll.apply_input(
            ui,
            ui.available_rect_before_wrap(),
            max_scroll,
            app.global_search.active,
        );
        // Never move the item being clicked, dragged, selected or renamed.
        let pointer_busy = ui.input(|i| i.pointer.any_down() || i.pointer.any_released())
            && ui.ctx().dragged_id() != Some(ui.id().with("scrollbar"));
        let interacting = app.is_item_dragging
            || app.external_drop_active
            || app.renaming_state.is_some()
            || app.rectangle_selection_state.is_some()
            || pointer_busy;
        if !interacting {
            let target = scroll.target();
            let (visual, measure) = scroll.measurement_range(ui, viewport);
            let anchor_y = if target >= measure.start
                && target + viewport <= measure.end
                && (target <= 0.0 || target >= max_scroll - 0.5 || focus.is_some())
            {
                target
            } else {
                visual
            };
            let anchor = Anchor::capture(&cache.gallery, anchor_y, viewport, focus);
            let top = measure.start;
            let span = measure.end - top;
            let pending = if listing.thumbnails {
                memory::pending_ratios(&app.pending_thumbnails, &app.thumbnail_request_epochs)
            } else {
                Default::default()
            };
            cache
                .hints
                .receive(&app.items, &app.thumbnail_request_epochs);
            if cache.refresh(sizing, top, span, |index| {
                listing.cached_ratio(app, index, &pending)
            }) {
                cache.gallery.restore_anchor(
                    anchor,
                    scroll,
                    &mut app.last_scroll_offset,
                    anchor_y,
                    viewport,
                );
                ui.ctx().request_repaint();
            }
            if listing.thumbnails
                && !skip_folder_media_reads
                && !app.navigation_state.is_recycle_bin_view
            {
                let top = top + (scroll.target() - target);
                let margin = sizing.margin(span);
                let visible = cache.gallery.visible(top, top + span);
                let near = cache.gallery.visible(top - margin, top + span + margin);
                let adjacent = (visible.end..near.end).chain((near.start..visible.start).rev());
                cache.hints.request(
                    ui.ctx(),
                    &app.items,
                    &app.thumbnail_request_epochs,
                    &app.disk_cache,
                    visible.chain(adjacent).map(|pos| cache.gallery.index(pos)),
                );
            }
        } else if ui.input(|i| i.pointer.any_released()) {
            ui.ctx().request_repaint();
        }
        let gallery = cache.gallery.clone();
        ui.data_mut(|data| data.insert_temp(id, cache));
        Some(gallery)
    }
}
