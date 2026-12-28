use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A search and all its pages share a cancellation token. A text edit or
/// refresh invalidates the old token before the replacement is dispatched.
#[derive(Clone, Debug, Default)]
pub struct SearchCancellation(Arc<AtomicBool>);

impl SearchCancellation {
    pub(crate) fn same_search(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::SearchCancellation;

    #[test]
    fn cancelling_a_search_invalidates_its_pages_but_not_the_replacement() {
        let original = SearchCancellation::default();
        let pending_page = original.clone();
        let replacement = SearchCancellation::default();
        assert!(original.same_search(&pending_page));
        assert!(!original.same_search(&replacement));

        original.cancel();

        assert!(pending_page.is_cancelled());
        assert!(!replacement.is_cancelled());
    }
}
