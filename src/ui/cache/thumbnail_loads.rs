//! Renderers reserve a path before their deferred actions reach the queue.
//! Only the dispatched request may finish or cancel that reservation.
use crate::workers::thumbnail::{ThumbnailLoadId, ThumbnailWorkerResult};
use rustc_hash::FxHashMap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct ThumbnailLoads {
    paths: FxHashMap<PathBuf, Option<ThumbnailLoadId>>,
    next_id: u64,
}

impl ThumbnailLoads {
    pub fn contains(&self, path: &Path) -> bool {
        self.paths.contains_key(path)
    }

    pub fn insert(&mut self, path: PathBuf) {
        self.paths.entry(path).or_default();
    }

    pub(crate) fn dispatch(&mut self, path: &Path) -> ThumbnailLoadId {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let id = ThumbnailLoadId::new(self.next_id).unwrap();
        if let Some(slot) = self.paths.get_mut(path) {
            *slot = Some(id);
        } else {
            // A direct retry after cloud hydration has no renderer reservation.
            self.paths.insert(path.to_owned(), Some(id));
        }
        id
    }

    pub(crate) fn id(&self, path: &Path) -> Option<ThumbnailLoadId> {
        self.paths.get(path).copied().flatten()
    }

    pub(crate) fn accepts(&self, path: &Path, id: Option<ThumbnailLoadId>) -> bool {
        match self.paths.get(path) {
            Some(current) => id.is_some() && *current == id,
            None => id.is_none(),
        }
    }

    pub(crate) fn accepts_result(
        &self,
        result: &ThumbnailWorkerResult,
        epochs: &HashMap<PathBuf, u64>,
    ) -> bool {
        let data = &result.data;
        // Navigation can retire a path's epoch. A late independent retry
        // from before that reset can have a *higher* number than the new file.
        self.accepts(&data.path, result.load_id)
            && data.request_epoch == epochs.get(&data.path).copied().unwrap_or(0)
    }

    pub(crate) fn dispatched(&self) -> impl Iterator<Item = (&PathBuf, ThumbnailLoadId)> {
        self.paths
            .iter()
            .filter_map(|(path, id)| Some((path, (*id)?)))
    }

    pub(crate) fn remove_except(&mut self, keep: &super::FxHashSet<PathBuf>) -> Vec<PathBuf> {
        self.paths
            .extract_if(|path, _| !keep.contains(path))
            .map(|(path, _)| path)
            .collect()
    }

    pub fn remove(&mut self, path: &Path) -> bool {
        self.paths.remove(path).is_some()
    }

    pub fn clear(&mut self) {
        // A worker can still be finishing a request from before navigation.
        self.paths.clear();
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.paths.shrink_to_fit();
    }
}

#[test]
fn late_results_cannot_consume_a_newer_load_even_for_the_same_revision() {
    let path = Path::new("image.png");
    let mut loads = ThumbnailLoads::default();
    let old = loads.dispatch(path);
    loads.clear();
    assert!(!loads.accepts(path, Some(old)));
    assert!(loads.accepts(path, None));
    loads.insert(path.to_owned());
    assert!(!loads.accepts(path, None));
    let current = loads.dispatch(path);
    assert!(!loads.accepts(path, Some(old)));
    assert!(!loads.accepts(path, None));
    assert!(loads.accepts(path, Some(current)));
    loads.remove(path);
    assert!(!loads.accepts(path, Some(current)));
}

#[test]
fn independent_retries_must_match_the_current_revision_even_after_navigation() {
    let path = PathBuf::from("retry.jpg");
    let loads = ThumbnailLoads::default();
    let result = ThumbnailWorkerResult {
        load_id: None,
        data: crate::domain::thumbnail::ThumbnailData {
            path: path.clone(),
            image_data: vec![255; 4].into(),
            width: 1,
            height: 1,
            requested_bucket: 512,
            generation: 2,
            request_epoch: 3,
            priority: crate::workers::thumbnail::ThumbnailPriority::Interactive,
            not_found: false,
            premultiplied: true,
        },
    };
    assert!(!loads.accepts_result(&result, &HashMap::new()));
    for epoch in [1, 3, 4] {
        let current = HashMap::from([(path.clone(), epoch)]);
        assert_eq!(loads.accepts_result(&result, &current), epoch == 3);
    }
}
