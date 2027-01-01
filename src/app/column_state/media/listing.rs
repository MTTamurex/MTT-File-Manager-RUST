//! Reuse known sizes first. Only unresolved files enter the shared I/O pool.
use super::*;
use crossbeam_channel::{bounded, RecvTimeoutError};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

const BATCH: usize = 64;
const FIRST_UPDATE: Duration = Duration::from_millis(150);
const UPDATE_INTERVAL: Duration = Duration::from_millis(650);

#[derive(Clone, Copy)]
pub(in crate::app::column_state) enum Cell {
    Pending,
    Missing,
    Size([u32; 2]),
}

pub(in crate::app::column_state) struct Listing {
    pub cells: Vec<Cell>,
    pub deferred: bool,
    known: usize,
}

// Retain the exact slot selected before the disk lookup. A watcher may
// invalidate it while the request is queued or a neighboring file is slow.
struct Pending {
    index: usize,
    result: Arc<OnceCell<Reading>>,
}

impl Listing {
    fn record(&mut self, index: usize, size: Option<[u32; 2]>, deferred: bool) {
        self.deferred |= deferred;
        self.known += usize::from(size.is_some());
        self.cells[index] = size.map_or(Cell::Missing, Cell::Size);
    }
}

struct Progress<F> {
    next: Instant,
    previous: usize,
    publish: F,
}

impl<F: FnMut(&Listing)> Progress<F> {
    fn update(&mut self, listing: &Listing) {
        if listing.known == self.previous || Instant::now() < self.next {
            return;
        }
        let start = Instant::now();
        (self.publish)(listing);
        self.previous = listing.known;
        // Leave time for actual reads when ranking a very large listing is expensive.
        self.next = Instant::now() + UPDATE_INTERVAL.max(start.elapsed() * 5);
    }
}

impl Cache {
    pub(in crate::app::column_state) fn scan(
        &self,
        items: &[FileEntry],
        cancelled: &AtomicBool,
        publish: impl FnMut(&Listing),
    ) -> Option<Listing> {
        let mut progress = Progress {
            next: Instant::now() + FIRST_UPDATE,
            previous: 0,
            publish,
        };
        let mut listing = Listing {
            cells: vec![Cell::Pending; items.len()],
            deferred: false,
            known: 0,
        };
        let mut missing = Vec::with_capacity(BATCH);
        for (batch, chunk) in items.chunks(BATCH).enumerate() {
            if cancelled.load(Ordering::Acquire) {
                return None;
            }
            let start = batch * BATCH;
            self.cached_batch(chunk, start, &mut listing, &mut missing);
            let more = start + chunk.len() < items.len();
            if more || !missing.is_empty() {
                progress.update(&listing);
            }
            // Resolve this batch before its slots can be evicted by later batches.
            if missing.is_empty() {
                continue;
            }
            if cancelled.load(Ordering::Acquire) {
                return None;
            }
            let Some(pool) = dimensions::readers() else {
                for Pending { index, result } in missing.drain(..) {
                    if cancelled.load(Ordering::Acquire) {
                        return None;
                    }
                    let item = &items[index];
                    let read = self.resolve(&item.path, item.into(), &result);
                    listing.record(index, read.size, read.retry_at.is_some());
                }
                continue;
            };
            // Keep at most one scan job per reader outstanding. A viewport
            // request should not sit behind a whole batch of background reads.
            pool.in_place_scope_fifo(|scope| {
                let mut remaining = missing.len();
                let (tx, rx) = bounded(remaining);
                let mut pending = missing.drain(..);
                let mut submit = || {
                    let Some(Pending { index, result }) = pending.next() else {
                        return;
                    };
                    let tx = tx.clone();
                    scope.spawn_fifo(move |_| {
                        if !cancelled.load(Ordering::Acquire) {
                            // The submitting thread retains a sender to refill
                            // the queue. Signal a panic there too, so it cannot
                            // wait indefinitely for a lost completion.
                            let read = catch_unwind(AssertUnwindSafe(|| {
                                let item = &items[index];
                                self.resolve(&item.path, item.into(), &result)
                            }));
                            let _ = tx.send((index, read));
                        }
                    });
                };
                for _ in 0..pool.current_num_threads() {
                    submit();
                }
                while remaining > 0 && !cancelled.load(Ordering::Acquire) {
                    match rx.recv_timeout(FIRST_UPDATE) {
                        Ok((index, Ok(read))) => {
                            listing.record(index, read.size, read.retry_at.is_some());
                            remaining -= 1;
                            submit();
                        }
                        Ok((_, Err(panic))) => resume_unwind(panic),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    if more || remaining > 0 {
                        progress.update(&listing);
                    }
                }
            });
        }
        (!cancelled.load(Ordering::Acquire)).then_some(listing)
    }

    fn cached_batch(
        &self,
        items: &[FileEntry],
        start: usize,
        listing: &mut Listing,
        missing: &mut Vec<Pending>,
    ) {
        let mut keys = Vec::new();
        let mut slots = Vec::new();
        for (offset, item) in items.iter().enumerate() {
            let index = start + offset;
            if !Self::eligible(item) {
                listing.cells[index] = Cell::Missing;
                continue;
            }
            let result = Self::entry(&mut self.entries().lock(), item).result.clone();
            if let Some(read) = result.get() {
                listing.record(index, read.size, read.retry_at.is_some());
                continue;
            }
            if self.0.disk.is_some() {
                if let Some(key) = Key::new(&item.path, item.into()) {
                    keys.push(key);
                    slots.push(Pending { index, result });
                    continue;
                }
            }
            missing.push(Pending { index, result });
        }
        if let Some(store) = self.0.disk.as_ref().filter(|_| !keys.is_empty()) {
            let mut hits = store.lookup(keys).into_iter();
            for Pending { index, result } in slots {
                if let Some(size) = hits.next().flatten() {
                    self.restore(&result, size);
                }
                if let Some(read) = result.get() {
                    listing.record(index, read.size, read.retry_at.is_some());
                } else {
                    missing.push(Pending { index, result });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intermediate_updates_require_new_dimensions_and_are_rate_limited() {
        let mut listing = Listing {
            cells: vec![Cell::Pending; 4],
            deferred: false,
            known: 0,
        };
        let mut snapshots = Vec::new();
        let mut progress = Progress {
            next: Instant::now(),
            previous: 0,
            publish: |listing: &Listing| snapshots.push(listing.known),
        };
        listing.record(2, None, true);
        progress.update(&listing);
        listing.record(1, Some([20, 10]), false);
        progress.update(&listing);
        listing.record(0, Some([10, 20]), false);
        progress.update(&listing);
        progress.next = Instant::now();
        progress.update(&listing);
        progress.next = Instant::now();
        progress.update(&listing);
        assert_eq!(snapshots, [1, 2]);
        assert!(listing.deferred);
        assert!(matches!(listing.cells[3], Cell::Pending));
    }
}
