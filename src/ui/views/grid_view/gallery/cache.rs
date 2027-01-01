//! Keep aspect ratios after textures leave the LRU. Only the viewport and
//! adjacent rows consult the thumbnail caches; the layout never opens files.
use super::{Gallery, GridLayout, GroupKey, GroupProjection, Sizing};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::FileEntry;
use crate::ui::cache::FxHashSet;
use crate::ui::views::vertical_scroll::VerticalScroll;
use eframe::egui;
use std::sync::{Arc, Weak};
use std::task::Poll;

mod hints;
mod history;
mod measurements;
mod memory;
mod opening;
#[cfg(test)]
mod tests;
mod viewport;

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
    history: Vec<history::Saved>,
    hints: hints::Hints,
    opening_since: Option<f64>,
    viewport: viewport::Viewport,
    pending: measurements::Pending,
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
        opening_time: Option<f64>,
    ) -> bool {
        // Filtering or sorting rebuilds the projection even when the filtered
        // count is unchanged. A sync badge update alone preserves item order.
        let reset =
            self.listing != Some(listing) || self.projection.as_ptr() != Arc::as_ptr(projection);
        if reset {
            let same_folder = self
                .listing
                .is_some_and(|old| old.generation == listing.generation);
            // Streaming, sorting and filtering can replace the projection
            // without restarting the opening deadline.
            let opening_time = if same_folder {
                self.opening_since
            } else {
                opening_time
            };
            let restored = self.switch_ratios(listing, projection, items, opening_time);
            self.listing = Some(listing);
            self.projection = Arc::downgrade(projection);
            self.hints.reproject(
                if listing.thumbnails { listing.count } else { 0 },
                same_folder,
            );
            if let Some(measured) = restored {
                self.hints.restore_measured(measured);
            }
        }
        if !reset && self.collapsed == *collapsed {
            return false;
        }
        self.collapsed.clone_from(collapsed);
        self.gallery = Arc::new(Gallery::project(listing.count, projection, collapsed));
        self.sizing = None;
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
        // A restored or clicked item needs the same protection as a keyboard
        // selection. Never pull it back after the user scrolls it out of view.
        if let Some(index) = focus {
            if let Some(position) = gallery
                .visible(scroll, scroll + viewport)
                .find(|&pos| gallery.index(pos) == index)
            {
                let rect = gallery.rects[position];
                let fully_visible =
                    rect.top() >= scroll - 0.5 && rect.bottom() <= scroll + viewport + 0.5;
                let fills_viewport =
                    rect.top() <= scroll + 0.5 && rect.bottom() >= scroll + viewport - 0.5;
                if fully_visible || fills_viewport {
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
                // For a card taller than the viewport, preserve the visible
                // portion instead of snapping to the top of the card.
                let room = viewport - rect.height();
                let inset = inset.clamp(room.min(0.0), room.max(0.0));
                (rect.top() - inset).clamp(0.0, max)
            }
            Self::Item { position, offset } => {
                let rect = gallery.rects[position];
                (rect.top() + offset.min(rect.height() - 1.0)).clamp(0.0, max)
            }
        }
    }
}

impl Gallery {
    fn reveal_requested(
        &self,
        requested: &mut bool,
        focus: Option<usize>,
        scroll: &mut VerticalScroll,
        viewport: f32,
    ) {
        if std::mem::take(requested) {
            if let Some(rect) = focus.and_then(|index| self.item_rect(index)) {
                let max_scroll = (self.height - viewport).max(0.0);
                scroll.reveal_now(rect.top()..rect.bottom(), viewport, max_scroll);
            }
        }
    }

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
        keyboard_navigation: bool,
        scroll: &mut VerticalScroll,
    ) -> Poll<Option<Arc<Self>>> {
        // The UI id separates the two file panels. Only the current listing
        // needs rectangles, group geometry and in-flight thumbnail lookups.
        let id = ui.id().with("grid_gallery");
        if !layout.is_gallery() {
            ui.data_mut(|data| data.get_temp_mut_or_default::<Cache>(id).hide());
            return Poll::Ready(None);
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
        let read_thumbnails = listing.thumbnails
            && !skip_folder_media_reads
            && !app.navigation_state.is_recycle_bin_view;
        let sizing = Sizing::new(layout, ui.available_width());
        let regroup = cache.project(
            listing,
            &app.items,
            &app.group_projection,
            collapsed,
            (read_thumbnails && !app.hold_visible_items_until_load_complete)
                .then(|| ui.input(|i| i.time)),
        );
        let viewport = ui.available_height();
        let focus = app.selected_item;
        let resized = cache.sizing != Some(sizing);
        if resized {
            let y = scroll.target();
            let anchor = if regroup {
                None
            } else {
                Anchor::capture(&cache.gallery, y, viewport, focus)
            };
            cache.sizing = Some(sizing);
            cache.pending = Default::default();
            cache.viewport = Default::default();
            Arc::make_mut(&mut cache.gallery).arrange(sizing, &cache.ratios);
            cache
                .gallery
                .restore_anchor(anchor, scroll, &mut app.last_scroll_offset, y, viewport);
        }

        // A tab change or cleared filter can restore a different item at the old
        // offset. Anchor the selected item before the first thumbnail measurement.
        cache
            .gallery
            .reveal_requested(&mut app.scroll_to_selected, focus, scroll, viewport);
        let previous = scroll.visual();
        scroll.apply_input(
            ui,
            ui.available_rect_before_wrap(),
            (cache.gallery.height - viewport).max(0.0),
            app.global_search.active,
        );
        // Never move the item being clicked, dragged, selected or renamed.
        let dragging_scrollbar = ui.ctx().dragged_id() == Some(ui.id().with("scrollbar"));
        let moving = dragging_scrollbar || scroll.target() != previous;
        let pointer_busy =
            ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) && !dragging_scrollbar;
        // A new listing or zoom has no painted card to protect yet.
        let interacting = !resized
            && cache.opening_since.is_none()
            && (app.is_item_dragging
                || app.external_drop_active
                || app.renaming_state.is_some()
                || app.rectangle_selection_state.is_some()
                || (pointer_busy && !moving && !keyboard_navigation));
        let order_pending = app.is_loading_folder
            || app.pending_items_rebuild
            || app.columns.sort_pending(app.column_pane())
            || if app.in_inactive_panel_context {
                app.inactive_final_items_rebuild_pending
            } else {
                app.items_rebuild_in_flight
            };
        if !interacting {
            let (visual, measure) = scroll.measurement_range(ui, viewport);
            cache.measure_viewport(app, listing, sizing, measure, regroup && read_thumbnails);
            let below = cache.changes_below(previous.max(visual) + viewport);
            let immediate = regroup
                || (!dragging_scrollbar && (below || (visual - previous).abs() >= viewport));
            if cache.measurements_ready(ui, immediate, moving, |gallery| {
                gallery.visible(visual, visual + viewport).any(|pos| {
                    let path = &app.items[gallery.index(pos)].path;
                    app.cache_manager.loading_set.contains(path)
                        || app.cache_manager.folder_preview_loading.contains(path)
                })
            }) {
                let anchor = if below {
                    None
                } else {
                    cache.measurement_anchor(visual, viewport, focus)
                };
                cache.apply_measurements(sizing);
                cache.gallery.restore_anchor(
                    anchor,
                    scroll,
                    &mut app.last_scroll_offset,
                    visual,
                    viewport,
                );
                ui.ctx().request_repaint();
            }
        } else if ui.input(|i| i.pointer.any_released()) {
            ui.ctx().request_repaint();
        }
        // A page key can reveal a new screen in this frame. Include its
        // destination before deciding which rows can paint.
        if keyboard_navigation {
            if let Some(rect) = cache
                .gallery
                .navigate(ui, focus)
                .and_then(|i| cache.gallery.item_rect(i))
            {
                scroll.reveal(
                    rect.top()..rect.bottom(),
                    viewport,
                    (cache.gallery.height - viewport).max(0.0),
                );
            }
        }
        let needed = if !interacting && read_thumbnails {
            let (_, bounds) = scroll.measurement_range(ui, viewport);
            if moving || keyboard_navigation {
                cache.opening_since = None;
            }
            cache.request_viewport(ui, app, sizing, bounds, order_pending)
        } else {
            0..0
        };
        let frame = if interacting {
            Poll::Ready(cache.gallery.clone())
        } else {
            cache.frame(ui, needed.clone(), order_pending, |index| {
                opening::can_load(app, index)
            })
        };
        if !needed.is_empty()
            && ((frame.is_pending() && !order_pending) || cache.gallery.retained_rows.is_some())
        {
            cache.load_visible_thumbnails(app, needed, moving);
        }
        if frame.is_pending() {
            // A restored selection may already have moved the viewport.
            scroll.finish(
                ui,
                &mut app.scroll_offset_y,
                &mut app.last_scroll_offset,
                &mut app.last_scroll_time,
            );
        }
        ui.data_mut(|data| data.insert_temp(id, cache));
        frame.map(Some)
    }
}
