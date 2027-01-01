//! Shared column preferences and bounded, asynchronous display-property cache.
pub(crate) mod choices;
mod display_source;
mod display_worker;
pub(crate) mod folder_widths;
mod grouping;
mod grouping_worker;
mod media;
mod rank_order;
mod sorting;
mod sorting_worker;
mod updates;

use crate::domain::file_entry::{FileEntry, SortMode};
use crate::domain::list_columns::{ColumnId, ColumnPreferences, PropertyId};
use crate::infrastructure::windows::column_properties::{
    self, PropertyColumn, PropertyDisplayValue,
};
use crossbeam_channel::{bounded, Receiver, Sender};
use eframe::egui;
use lru::LruCache;
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

const RETRY_DELAY: Duration = Duration::from_secs(5);

impl crate::app::ImageViewerApp {
    /// Both panels use the same app state when rendering. Follow the physical
    /// pane across focus changes for all column work, including Miller parents.
    pub(crate) fn column_pane(&self) -> usize {
        usize::from(
            matches!(
                self.dual_panel_active,
                crate::app::dual_panel::ActivePanel::Right
            ) ^ self.in_inactive_panel_context,
        )
    }

    fn column_interaction_active(&self) -> bool {
        let media = matches!(self.sort_mode, SortMode::Column(ColumnId::Media(_)))
            || matches!(
                self.group_mode,
                crate::domain::file_entry::GroupMode::Column(ColumnId::Media(_))
            );
        (media && updates::media_input_active(&self.ui_ctx, self.last_scroll_time.elapsed()))
            || self.rectangle_selection_state.is_some()
            || self.is_item_dragging
            || self.external_drop_active
            || self.renaming_state.is_some()
            || self.context_menu.is_open
    }
}

struct CachedValue {
    value: PropertyDisplayValue,
    retry_at: Option<Instant>,
}

impl CachedValue {
    fn new(text: Option<PropertyDisplayValue>, now: Instant) -> Self {
        let retry_at = text.is_none().then_some(now + RETRY_DELAY);
        Self {
            value: text.unwrap_or_else(|| PropertyDisplayValue::Text(String::new())),
            retry_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ValueKey {
    path: PathBuf,
    modified: u64,
    size: u64,
    created: Option<u64>,
    is_dir: bool,
    generation: usize,
    property: PropertyId,
}

impl ValueKey {
    fn new(
        item: &crate::domain::file_entry::FileEntry,
        generation: usize,
        property: PropertyId,
    ) -> Self {
        Self {
            path: item.path.clone(),
            modified: item.modified,
            size: item.size,
            created: item.created,
            is_dir: item.is_dir,
            generation,
            property,
        }
    }
}

pub struct ColumnState {
    pub(crate) folder_widths: folder_widths::FolderWidths,
    pub(crate) content_revision: u64,
    pub preferences: ColumnPreferences,
    pub catalog: Vec<PropertyColumn>,
    pub catalog_loaded: bool,
    pub catalog_failed: bool,
    pub show_picker: bool,
    pub picker_owner: Option<egui::Id>,
    pub picker_search: String,
    sender: Option<Sender<display_worker::DisplayRequest>>,
    receiver: Receiver<(ValueKey, Option<PropertyDisplayValue>)>,
    catalog_receiver: Receiver<Result<Vec<PropertyColumn>, ()>>,
    values: LruCache<ValueKey, CachedValue>,
    pending: HashMap<ValueKey, Arc<AtomicBool>>,
    display_sources: display_source::DisplaySources,
    media: media::Cache,
    media_revision: u64,
    sorting: sorting::ColumnSorting,
    grouping: grouping::ColumnGrouping,
}

impl ColumnState {
    pub(crate) fn sort_pending(&self, pane: usize) -> bool {
        self.sorting.pending(pane)
    }

    pub(crate) fn new(
        mut preferences: ColumnPreferences,
        buttons: &[SortMode],
        ctx: egui::Context,
        disk_cache: Arc<crate::infrastructure::disk_cache::ThumbnailDiskCache>,
    ) -> Self {
        // Tags and location columns are available before the Windows worker finishes.
        choices::quick_sort::sync_details(&mut preferences, &[], buttons);
        let (sender, receiver) = display_worker::start();
        let (catalog_sender, catalog_receiver) = bounded(1);
        let started = crate::spawn_named("column-catalog", move || {
            let com = crate::infrastructure::windows::metadata::utils::ComGuard::new();
            let catalog = if com.is_some() {
                column_properties::catalog().map_err(|_| ())
            } else {
                Err(())
            };
            let _ = catalog_sender.send(catalog);
            ctx.request_repaint();
        })
        .is_ok();
        Self {
            folder_widths: Default::default(),
            content_revision: 0,
            preferences,
            catalog: Vec::new(),
            catalog_loaded: false,
            catalog_failed: !started,
            show_picker: false,
            picker_owner: None,
            picker_search: String::new(),
            sender,
            receiver,
            catalog_receiver,
            values: LruCache::new(NonZeroUsize::new(8192).unwrap()),
            pending: HashMap::new(),
            display_sources: Default::default(),
            media: media::Cache::with_disk(disk_cache),
            media_revision: 0,
            sorting: sorting::ColumnSorting::new(),
            grouping: grouping::ColumnGrouping::new(),
        }
    }

    pub(crate) fn sync_quick_sort(&mut self, buttons: &[SortMode]) {
        choices::quick_sort::sync_details(&mut self.preferences, &self.catalog, buttons);
    }

    /// Publish the catalog before the toolbar so the menus and both panes see the same columns.
    pub(crate) fn poll_catalog(&mut self, buttons: &[SortMode]) {
        if self.catalog_loaded || self.catalog_failed {
            return;
        }
        match self.catalog_receiver.try_recv() {
            Ok(Ok(catalog)) => {
                self.catalog = catalog;
                self.sync_quick_sort(buttons);
            }
            Ok(Err(())) | Err(crossbeam_channel::TryRecvError::Disconnected) => {
                self.catalog_failed = true;
            }
            Err(crossbeam_channel::TryRecvError::Empty) => return,
        }
        self.catalog_loaded = true;
        self.content_revision = self.content_revision.wrapping_add(1);
    }

    pub fn poll(&mut self) {
        if self.media.take_changes() {
            self.content_revision = self.content_revision.wrapping_add(1);
        }
        loop {
            match self.receiver.try_recv() {
                Ok((key, text)) => {
                    self.content_revision = self.content_revision.wrapping_add(1);
                    self.pending.remove(&key);
                    self.values.put(key, CachedValue::new(text, Instant::now()));
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.pending.clear();
                    self.sender = None;
                    break;
                }
            }
        }
    }

    pub(super) fn set_display_source(
        &mut self,
        pane: usize,
        source: Option<(usize, &std::path::Path)>,
    ) {
        self.display_sources.set(pane, source);
        self.pending
            .retain(|_, cancelled| !cancelled.load(Ordering::Acquire));
    }

    pub fn value(
        &mut self,
        ctx: &egui::Context,
        item: &crate::domain::file_entry::FileEntry,
        generation: usize,
        property: PropertyId,
    ) -> String {
        if property == column_properties::DATE_CREATED {
            if let Some(created) = item.created.filter(|&created| created > 0) {
                return crate::infrastructure::windows::format_date(created);
            }
        }
        let key = ValueKey::new(item, generation, property);
        if let Some(value) = self.values.get(&key) {
            if let Some(retry_at) = value.retry_at {
                let now = Instant::now();
                if now < retry_at {
                    ctx.request_repaint_after(retry_at - now);
                    return value.value.text();
                }
            } else {
                return value.value.text();
            }
        }
        self.request_values(ctx, item, generation, std::iter::once(property));
        String::new()
    }

    pub(crate) fn invalidate_dimensions(&mut self, path: &std::path::Path) {
        if self.media.invalidate(path) {
            self.media_revision = self.media_revision.wrapping_add(1);
            self.content_revision = self.content_revision.wrapping_add(1);
        }
    }

    pub(crate) fn cached_dimensions(&self, item: &FileEntry) -> Option<[u32; 2]> {
        self.media.peek(item)
    }

    fn request_values(
        &mut self,
        ctx: &egui::Context,
        item: &FileEntry,
        generation: usize,
        properties: impl IntoIterator<Item = PropertyId>,
    ) {
        self.request_cells(
            ctx,
            item,
            generation,
            properties.into_iter().map(ColumnId::Property),
        );
    }

    /// Queue a single file with all its enabled properties, instead of reopening it per cell.
    pub(crate) fn request_cells(
        &mut self,
        ctx: &egui::Context,
        item: &FileEntry,
        generation: usize,
        columns: impl IntoIterator<Item = ColumnId>,
    ) {
        let now = Instant::now();
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        let mut needs_dimensions = false;
        for column in columns {
            let ColumnId::Property(property) = column else {
                needs_dimensions |= matches!(column, ColumnId::Media(_));
                continue;
            };
            if !seen.insert(property) {
                continue;
            }
            if property == column_properties::DATE_CREATED
                && item.created.is_some_and(|value| value > 0)
            {
                continue;
            }
            let key = ValueKey::new(item, generation, property);
            if self
                .pending
                .get(&key)
                .is_some_and(|cancelled| !cancelled.load(Ordering::Acquire))
            {
                continue;
            }
            if let Some(value) = self.values.peek(&key) {
                match value.retry_at {
                    None => continue,
                    Some(retry) if retry > now => {
                        ctx.request_repaint_after(retry - now);
                        continue;
                    }
                    _ => {}
                }
            }
            keys.push(key);
        }
        let dimensions = needs_dimensions
            .then(|| self.media.request(item, ctx))
            .flatten();
        if keys.is_empty() && dimensions.is_none() {
            return;
        }
        if let Some(sender) = &self.sender {
            let request = display_worker::DisplayRequest {
                keys,
                dimensions,
                ctx: ctx.clone(),
                cancelled: self.display_sources.current.clone(),
            };
            // Only successfully queued cells become pending, including when the queue is full.
            let pending = request.keys.clone();
            if sender.try_send(request).is_ok() {
                self.pending.extend(
                    pending
                        .into_iter()
                        .map(|key| (key, self.display_sources.current.clone())),
                );
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
    }

    /// Inspect existing metadata for layout measurement without scheduling I/O or changing LRU priority.
    pub(crate) fn cached_value(
        &self,
        item: &crate::domain::file_entry::FileEntry,
        generation: usize,
        property: PropertyId,
    ) -> Option<String> {
        if property == column_properties::DATE_CREATED {
            if let Some(created) = item.created.filter(|&created| created > 0) {
                return Some(crate::infrastructure::windows::format_date(created));
            }
        }
        self.values
            .peek(&ValueKey::new(item, generation, property))
            .filter(|value| value.retry_at.is_none())
            .map(|value| value.value.text())
    }
}

#[cfg(test)]
#[path = "column_state/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "column_state/media_tests.rs"]
mod media_tests;
