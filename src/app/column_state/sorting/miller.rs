//! Miller parents own separate listings. Process the closest parent first, with
//! at most one background sort per pane, leaving the focused sort worker free.
use super::super::{rank_order, RETRY_DELAY};
use super::*;
use crate::app::miller_columns_state::MillerColumnsState;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Weak,
    time::Instant,
};

#[derive(Default)]
pub(super) struct Ancestors {
    revision: u64,
    listings: HashMap<PathBuf, Snapshot>,
}

struct Snapshot {
    source: Weak<Vec<FileEntry>>,
    pending: Option<Pending>,
    retry_at: Option<Instant>,
}

struct Pending {
    cancelled: Arc<AtomicBool>,
    result: Receiver<Update<SortResult>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl Snapshot {
    fn update(&mut self, items: &mut Arc<Vec<FileEntry>>, ctx: &egui::Context, busy: bool) -> bool {
        // Miller replaces the Arc on navigation, invalidation or a new sort signature.
        if self.source.as_ptr() != Arc::as_ptr(items) {
            return false;
        }
        if busy {
            return true;
        }
        if let Some(job) = &self.pending {
            match job.result.try_recv() {
                Ok(first) => {
                    let result = job.result.try_iter().last().unwrap_or(first).value;
                    rank_order::apply(Arc::make_mut(items).as_mut_slice(), &result.ranks);
                    self.source = Arc::downgrade(items);
                    if result.partial {
                        ctx.request_repaint();
                        return true;
                    }
                    self.pending = None;
                    self.retry_at = result.deferred.then_some(Instant::now() + RETRY_DELAY);
                }
                Err(crossbeam_channel::TryRecvError::Empty) => return true,
                Err(crossbeam_channel::TryRecvError::Disconnected) => return false,
            }
        }
        if let Some(retry) = self.retry_at {
            let now = Instant::now();
            if retry <= now {
                return false;
            }
            ctx.request_repaint_after(retry - now);
        }
        true
    }
}

impl Ancestors {
    pub(super) fn clear(&mut self) {
        self.listings.clear();
    }

    fn next<'a>(
        &mut self,
        columns: &mut MillerColumnsState,
        directories: &'a [PathBuf],
        ctx: &egui::Context,
        busy: bool,
    ) -> Option<(&'a Path, Arc<Vec<FileEntry>>)> {
        self.listings.retain(|path, snapshot| {
            directories.contains(path)
                && columns
                    .listing_mut(path)
                    .is_some_and(|items| snapshot.update(items, ctx, busy))
        });
        if busy
            || self
                .listings
                .values()
                .any(|snapshot| snapshot.pending.is_some())
        {
            return None;
        }
        directories.iter().rev().find_map(|path| {
            if self.listings.contains_key(path) {
                return None;
            }
            let items = columns.get_arc(path)?;
            (items.len() > 1).then_some((path.as_path(), items))
        })
    }

    fn start(&mut self, path: &Path, request: SortRequest) {
        let (sender, result) = bounded(2);
        self.listings.insert(
            path.to_owned(),
            Snapshot {
                source: Arc::downgrade(&request.items),
                pending: Some(Pending {
                    cancelled: request.cancelled.clone(),
                    result,
                }),
                retry_at: None,
            },
        );
        rayon::spawn(move || {
            publish(
                &sender,
                request.signature,
                &request.cancelled,
                &request.ctx,
                |send| run_with_progress(&request, send),
            );
        });
    }
}

impl ImageViewerApp {
    pub(crate) fn refresh_miller_media_sort(
        &mut self,
        ctx: &egui::Context,
        directories: &[PathBuf],
    ) {
        let SortMode::Column(column @ ColumnId::Media(_)) = self.sort_mode else {
            return;
        };
        let pane = self.column_pane();
        let busy = self.column_interaction_active();
        let state = &mut self.columns.sorting.ancestors[pane];
        if state.revision != self.columns.media_revision {
            state.clear();
            state.revision = self.columns.media_revision;
        }
        if directories.is_empty() || self.is_loading_folder {
            state.clear();
            return;
        }
        if let Some((directory, items)) =
            state.next(&mut self.miller_columns, directories, ctx, busy)
        {
            state.start(
                directory,
                SortRequest {
                    signature: 0,
                    items,
                    column,
                    media: self.columns.media.clone(),
                    descending: self.sort_descending,
                    folders: self.folders_position,
                    tags: Default::default(),
                    definitions: Default::default(),
                    cancelled: Default::default(),
                    ctx: ctx.clone(),
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miller_keeps_a_partial_job_and_applies_the_latest_result_after_a_drag() {
        let mut items = Arc::new(vec![
            FileEntry::from_path("first.png".into(), false),
            FileEntry::from_path("second.png".into(), false),
        ]);
        let ctx = egui::Context::default();
        let (sender, result) = bounded(2);
        let mut snapshot = Snapshot {
            source: Arc::downgrade(&items),
            pending: Some(Pending {
                cancelled: Default::default(),
                result,
            }),
            retry_at: None,
        };
        let send = |partial: bool| {
            sender
                .send(Update {
                    signature: 0,
                    cancelled: Default::default(),
                    value: SortResult {
                        ranks: HashMap::from([
                            ("first.png".into(), usize::from(partial)),
                            ("second.png".into(), usize::from(!partial)),
                        ]),
                        partial,
                        ..Default::default()
                    },
                })
                .unwrap();
        };
        send(true);
        assert!(snapshot.update(&mut items, &ctx, false));
        assert_eq!(items[0].name, "second.png");
        assert!(snapshot.pending.is_some());
        send(true);
        send(false);
        assert!(snapshot.update(&mut items, &ctx, true));
        assert_eq!(items[0].name, "second.png");
        assert!(snapshot.update(&mut items, &ctx, false));
        assert_eq!(items[0].name, "first.png");
        assert!(snapshot.pending.is_none());
    }

    #[test]
    fn miller_waits_for_interactions_and_rejects_replaced_listings() {
        let mut items = Arc::new(vec![
            FileEntry::from_path("first.png".into(), false),
            FileEntry::from_path("second.png".into(), false),
        ]);
        let original = items.clone();
        let ctx = egui::Context::default();
        let (sender, result) = bounded(1);
        let mut snapshot = Snapshot {
            source: Arc::downgrade(&items),
            pending: Some(Pending {
                cancelled: Default::default(),
                result,
            }),
            retry_at: None,
        };
        sender
            .send(Update {
                signature: 0,
                cancelled: Default::default(),
                value: SortResult {
                    ranks: HashMap::from([(items[0].path.clone(), 1), (items[1].path.clone(), 0)]),
                    partial: false,
                    deferred: true,
                    missing_column: None,
                },
            })
            .unwrap();
        assert!(snapshot.update(&mut items, &ctx, true));
        assert!(Arc::ptr_eq(&items, &original));
        assert!(snapshot.update(&mut items, &ctx, false));
        assert_eq!(items[0].path, original[1].path);
        assert!(snapshot.pending.is_none());
        assert!(snapshot.retry_at.is_some());
        assert!(snapshot.update(&mut items, &ctx, false));
        assert!(!snapshot.update(&mut original.clone(), &ctx, false));
        snapshot.retry_at = Some(Instant::now());
        assert!(!snapshot.update(&mut items, &ctx, false));
    }
}
