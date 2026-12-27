//! Narrow folder-cover work to the span containing directories. A file-only
//! listing needs one scan per snapshot, even when uploads span many frames.
use super::{helpers::visible_listing_for_snapshot, FileEntry, PanelSnapshot};
use std::ops::Range;
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(in crate::app) struct FolderRows {
    active: FolderSpan,
    inactive: FolderSpan,
}

impl FolderRows {
    pub(in crate::app) fn for_panels<'a>(
        &mut self,
        active: &'a Arc<Vec<FileEntry>>,
        inactive: Option<&'a PanelSnapshot>,
    ) -> [&'a [FileEntry]; 2] {
        let other = inactive.map(visible_listing_for_snapshot);
        [
            self.active.get(active),
            other.map_or(&[], |items| self.inactive.get(items)),
        ]
    }
}

#[derive(Default)]
struct FolderSpan {
    snapshot: Weak<Vec<FileEntry>>,
    range: Range<usize>,
}

impl FolderSpan {
    fn get<'a>(&mut self, items: &'a Arc<Vec<FileEntry>>) -> &'a [FileEntry] {
        // Arc::make_mut detaches weak references even for in-place updates.
        // Holding a weak reference also prevents pointer reuse across panels.
        if self.snapshot.as_ptr() != Arc::as_ptr(items) {
            self.range = match items.iter().position(|item| item.is_dir) {
                Some(first) => first..items.iter().rposition(|item| item.is_dir).unwrap() + 1,
                None => 0..0,
            };
            self.snapshot = Arc::downgrade(items);
        }
        &items[self.range.clone()]
    }
}

#[test]
fn folder_spans_follow_compact_panels_and_listing_replacements() {
    let file = || FileEntry::from_path("image.jpg".into(), false);
    let dir = || FileEntry::from_path("folder".into(), true);
    let mut active = Arc::new(vec![file(); 500]);
    let mut other = crate::tabs::test_panel_snapshot("C:\\");
    other.items_snapshot_compact = true;
    other.all_items = Arc::new(vec![file(), dir(), file(), dir(), file()]);
    let mut rows = FolderRows::default();
    for _ in 0..2 {
        let [a, b] = rows.for_panels(&active, Some(&other));
        assert!(a.is_empty());
        assert_eq!(b.len(), 3);
        assert_eq!(b.iter().filter(|item| item.is_dir).count(), 2);
        assert_eq!(Arc::strong_count(&active), 1);
    }
    Arc::make_mut(&mut active)[400] = dir();
    other.items = Arc::new(vec![file()]);
    let [a, b] = rows.for_panels(&active, Some(&other));
    assert_eq!(a.len(), 1);
    assert!(a[0].is_dir);
    assert!(b.is_empty());
    assert!(rows.for_panels(&active, None)[1].is_empty());
}
