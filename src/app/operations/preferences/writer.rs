//! One in-flight transaction plus one replaceable full snapshot. No SQLite work
//! or database locks run on the submitting thread, including the final flush.
use crate::infrastructure::app_state_db::AppStateDb;
use crossbeam_channel::{bounded, Receiver, Sender};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

type Entries = Vec<(&'static str, String)>;
type Snapshot = (u64, Entries, Instant);

pub(crate) struct PreferenceWriter {
    db: Arc<AppStateDb>,
    requests: Sender<Snapshot>,
    replace: Receiver<Snapshot>,
    wake: Receiver<()>,
    persisted: Arc<AtomicU64>,
    failed: Arc<AtomicU64>,
    reported_failure: AtomicU64,
    stopped: Arc<OnceLock<Entries>>,
    next: u64,
}

impl PreferenceWriter {
    pub(crate) fn new(db: Arc<AppStateDb>) -> std::io::Result<Self> {
        let (requests, rx) = bounded::<Snapshot>(1);
        let replace = rx.clone();
        let (done, wake) = bounded(1);
        let persisted = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(AtomicU64::new(0));
        let success = persisted.clone();
        let failure = failed.clone();
        let stopped = Arc::new(OnceLock::new());
        let mut worker = WorkerLifetime {
            stopped: stopped.clone(),
            pending: Vec::new(),
        };
        let target = db.clone();
        std::thread::Builder::new()
            .name("preferences-writer".into())
            .spawn(move || {
                while let Ok((id, mut snapshot, queued)) = rx.recv() {
                    let started = Instant::now();
                    let queue_wait = started.saturating_duration_since(queued);
                    // A following snapshot may omit a one-time edit.
                    merge_omitted_preferences(std::mem::take(&mut worker.pending), &mut snapshot);
                    worker.pending = snapshot;
                    let result = if worker
                        .pending
                        .iter()
                        .any(|(key, _)| key.starts_with("shortcut_"))
                    {
                        target.set_preferences_batch_with_related(
                            &worker.pending,
                            "shortcut_*",
                            crate::app::shortcuts::ShortcutBindings::recovered_preferences,
                        )
                    } else {
                        target.set_preferences_batch(&worker.pending)
                    };
                    if result.is_ok() {
                        worker.pending.clear();
                        success.store(id, Ordering::Release);
                    } else {
                        failure.store(id, Ordering::Release);
                    }
                    let _ = done.try_send(());
                    crate::infrastructure::diagnostic_logger::diag_info(
                        "preferences",
                        "write_completed",
                        &[
                            crate::infrastructure::diagnostic_logger::field_u64("request_id", id),
                            crate::infrastructure::diagnostic_logger::field_bool(
                                "success",
                                result.is_ok(),
                            ),
                            crate::infrastructure::diagnostic_logger::field_duration_ms(
                                "queue_wait",
                                queue_wait,
                            ),
                            crate::infrastructure::diagnostic_logger::field_duration_ms(
                                "duration",
                                started.elapsed(),
                            ),
                        ],
                    );
                }
            })?;
        Ok(Self {
            db,
            requests,
            replace,
            wake,
            persisted,
            failed,
            reported_failure: AtomicU64::new(0),
            stopped,
            next: 0,
        })
    }

    pub(crate) fn submit(&mut self, mut snapshot: Entries) -> Option<u64> {
        if let Some(interrupted) = self.stopped.get() {
            // Leave both batches intact if starting the replacement fails.
            let mut replacement = Self::new(self.db.clone()).ok()?;
            replacement.next = self.next;
            replacement
                .persisted
                .store(self.persisted.load(Ordering::Acquire), Ordering::Release);
            // New edits take precedence over queued edits, then the interrupted write.
            if let Ok((_, queued, _)) = self.replace.try_recv() {
                merge_omitted_preferences(queued, &mut snapshot);
            }
            merge_omitted_preferences(interrupted.clone(), &mut snapshot);
            *self = replacement;
        }
        self.next += 1;
        let id = self.next;
        let request = (id, snapshot, Instant::now());
        match self.requests.try_send(request) {
            Ok(()) => Some(id),
            Err(crossbeam_channel::TrySendError::Full(mut request)) => {
                if let Ok((_, previous, _)) = self.replace.try_recv() {
                    merge_omitted_preferences(previous, &mut request.1);
                }
                self.requests.try_send(request).ok().map(|_| id)
            }
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => None,
        }
    }

    pub(crate) fn take_failure(&self) -> bool {
        let failed = self.failed.load(Ordering::Acquire);
        failed > self.persisted.load(Ordering::Acquire)
            && failed > self.reported_failure.fetch_max(failed, Ordering::AcqRel)
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.persisted.load(Ordering::Acquire) < self.next
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.stopped.get().is_some()
    }

    pub(crate) fn retry_failed(&mut self) -> Option<u64> {
        // A live worker picks up failed entries with its next queued request.
        if !self.has_pending()
            || (!self.is_stopped() && self.failed.load(Ordering::Acquire) != self.next)
        {
            return None;
        }
        self.submit(Vec::new())
    }

    pub(crate) fn wait(&self, id: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.persisted.load(Ordering::Acquire) >= id {
                return true;
            }
            if self.failed.load(Ordering::Acquire) >= id {
                return false;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() || self.wake.recv_timeout(remaining).is_err() {
                return false;
            }
        }
    }
}

// Publish the uncommitted batch together with the stop signal, even on unwind.
struct WorkerLifetime {
    stopped: Arc<OnceLock<Entries>>,
    pending: Entries,
}

impl Drop for WorkerLifetime {
    fn drop(&mut self) {
        let _ = self.stopped.set(std::mem::take(&mut self.pending));
    }
}

// Snapshots can omit keys (e.g. last_folder in a virtual view). A newer
// snapshot supersedes matching keys, not updates to keys it does not contain.
fn merge_omitted_preferences(previous: Entries, latest: &mut Entries) {
    if !previous.is_empty() {
        let keys: std::collections::HashSet<_> = latest.iter().map(|(key, _)| *key).collect();
        latest.extend(previous.into_iter().filter(|(key, _)| !keys.contains(key)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocked_database_does_not_block_submission_or_final_deadline() {
        let db = Arc::new(AppStateDb::new_in_memory().unwrap());
        let mut writer = PreferenceWriter::new(db.clone()).unwrap();
        // The in-memory reader shares the writer lock. A long SQLite query
        // is unnecessary: use the same process-local lock deterministically.
        let guard = db.test_hold_writer();
        let start = Instant::now();
        let old = writer.submit(vec![("key", "old".into())]).unwrap();
        let latest = writer.submit(vec![("key", "latest".into())]).unwrap();
        assert!(latest > old);
        assert!(!writer.wait(latest, Duration::from_millis(20)));
        assert!(start.elapsed() < Duration::from_secs(1));
        drop(guard);
        assert!(writer.wait(latest, Duration::from_secs(2)));
        assert_eq!(db.get_preference("key").as_deref(), Some("latest"));
    }

    #[test]
    fn failed_transaction_is_reported_and_a_new_snapshot_can_recover() {
        let db = Arc::new(AppStateDb::new_in_memory().unwrap());
        db.test_hold_writer().execute_batch("CREATE TRIGGER fail_preference BEFORE INSERT ON user_preferences BEGIN SELECT RAISE(FAIL, 'test failure'); END;").unwrap();
        let mut writer = PreferenceWriter::new(db.clone()).unwrap();
        let failed = writer
            .submit(vec![
                ("key", "old".into()),
                ("one_time_edit", "saved".into()),
            ])
            .unwrap();
        assert!(!writer.wait(failed, Duration::from_secs(2)));
        assert!(writer.take_failure());
        assert!(!writer.take_failure());
        // Observing an error must not erase the completion outcome used by wait.
        assert!(!writer.wait(failed, Duration::from_secs(2)));
        db.test_hold_writer()
            .execute_batch("DROP TRIGGER fail_preference;")
            .unwrap();
        let guard = db.test_hold_writer();
        let latest = writer.submit(vec![("key", "latest".into())]).unwrap();
        assert!(writer.has_pending());
        assert!(writer.retry_failed().is_none());
        drop(guard);
        assert!(writer.wait(latest, Duration::from_secs(2)));
        assert!(!writer.has_pending());
        assert_eq!(db.get_preference("key").as_deref(), Some("latest"));
        assert_eq!(db.get_preference("one_time_edit").as_deref(), Some("saved"));
    }

    #[test]
    fn coalescing_preserves_omitted_keys_and_uses_latest_matching_values() {
        let mut latest = vec![("view_mode", "virtual".to_string())];
        merge_omitted_preferences(
            vec![
                ("view_mode", "list".into()),
                ("last_folder", "folder".into()),
            ],
            &mut latest,
        );
        assert_eq!(
            latest,
            vec![
                ("view_mode", "virtual".into()),
                ("last_folder", "folder".into())
            ]
        );
    }

    fn paused_writer() -> (PreferenceWriter, WorkerLifetime) {
        let (requests, rx) = bounded(1);
        let (_done, wake) = bounded(1);
        let worker = WorkerLifetime {
            stopped: Arc::new(OnceLock::new()),
            pending: Vec::new(),
        };
        let writer = PreferenceWriter {
            db: Arc::new(AppStateDb::new_in_memory().unwrap()),
            requests,
            replace: rx,
            wake,
            persisted: Arc::new(AtomicU64::new(0)),
            failed: Arc::new(AtomicU64::new(0)),
            reported_failure: AtomicU64::new(0),
            stopped: worker.stopped.clone(),
            next: 0,
        };
        (writer, worker)
    }

    #[test]
    fn stopped_worker_is_not_mistaken_for_a_live_channel() {
        let (mut writer, worker) = paused_writer();
        let saved = writer.submit(vec![("key", "old".into())]).unwrap();
        let (_, entries, _) = writer.replace.try_recv().unwrap();
        let db = writer.db.clone();
        db.set_preferences_batch(&entries).unwrap();
        writer.persisted.store(saved, Ordering::Release);
        drop(worker);
        assert!(writer.retry_failed().is_none());
        db.set_preference("key", "other window").unwrap();
        let guard = db.test_hold_writer();
        let id = writer
            .submit(vec![("another_key", "value".into())])
            .unwrap();
        assert!(writer.wait(saved, Duration::ZERO));
        assert!(!writer.wait(id, Duration::ZERO));
        drop(guard);
        assert!(writer.wait(id, Duration::from_secs(2)));
        assert_eq!(db.get_preference("key").as_deref(), Some("other window"));
        assert_eq!(db.get_preference("another_key").as_deref(), Some("value"));
    }

    #[test]
    fn stopped_writer_retries_an_accepted_command_bar_edit() {
        use crate::app::explorer_preferences::ExplorerPreferences;
        use crate::app::sidebar_mode::SidebarMode;

        let prefs = ExplorerPreferences {
            hide_command_bar: true,
            ..Default::default()
        };
        for in_flight in [false, true] {
            let (mut writer, mut worker) = paused_writer();
            let id = writer.submit(vec![prefs.command_bar_preference()]).unwrap();
            if in_flight {
                worker.pending = writer.replace.try_recv().unwrap().1;
                writer
                    .submit(vec![("upload_budget_ms", "5".into())])
                    .unwrap();
            }
            drop(worker);
            writer
                .db
                .set_preferences_batch(&[SidebarMode::Compact.preference()])
                .unwrap();
            let retry = writer.retry_failed().expect("accepted edit needs a retry");
            assert!(retry > id);
            assert!(writer.wait(retry, Duration::from_secs(2)));
            assert!(!writer.has_pending());
            assert!(writer.retry_failed().is_none());
            let saved = ExplorerPreferences::load(&writer.db.get_all_preferences());
            assert!(saved.hide_command_bar);
            assert_eq!(saved.sidebar_mode, SidebarMode::Compact);
        }
    }

    #[test]
    fn restarting_keeps_the_newest_edit_for_each_key() {
        let (mut writer, mut worker) = paused_writer();
        writer
            .submit(vec![("first", "old".into()), ("second", "old".into())])
            .unwrap();
        worker.pending = writer.replace.try_recv().unwrap().1;
        writer
            .submit(vec![
                ("first", "queued".into()),
                ("second", "queued".into()),
            ])
            .unwrap();
        drop(worker);

        let id = writer.submit(vec![("first", "new".into())]).unwrap();
        assert!(writer.wait(id, Duration::from_secs(2)));
        assert_eq!(writer.db.get_preference("first").as_deref(), Some("new"));
        assert_eq!(
            writer.db.get_preference("second").as_deref(),
            Some("queued")
        );
    }

    #[test]
    fn full_request_slot_merges_sparse_snapshots_without_growing_the_queue() {
        // Deliberately do not start a consumer, so every replacement takes the
        // Full branch deterministically rather than racing a worker thread.
        let (mut writer, _worker) = paused_writer();
        writer
            .submit(vec![("last_folder", "folder".into())])
            .unwrap();
        for _ in 0..100 {
            writer.submit(vec![("view_mode", "list".into())]).unwrap();
        }
        let (_, snapshot, _) = writer.replace.try_recv().unwrap();
        assert!(snapshot.contains(&("last_folder", "folder".into())));
        assert!(snapshot.contains(&("view_mode", "list".into())));
        assert!(writer.replace.try_recv().is_err());
    }
}
