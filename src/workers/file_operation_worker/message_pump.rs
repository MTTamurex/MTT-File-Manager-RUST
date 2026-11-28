//! Keep each worker's STA responsive to COM/OLE calls while waiting for work,
//! without polling.
//!
//! Workers used to wake every 50 ms (4 workers = 80 wakeups/s with the app
//! idle) to check the request channel between message-queue peeks. A
//! dispatcher thread now blocks on the request channel, moves each request to
//! an internal queue and posts a wake message to every worker. Idle workers
//! sleep in `GetMessageW`, which still serves the COM/OLE/Shell messages their
//! apartment needs. A worker always checks the queue before sleeping, and the
//! dispatcher posts only after queueing, so a request cannot be missed.

use super::FileOperationRequest;
use crossbeam_channel::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG,
    PM_NOREMOVE, PM_REMOVE, WM_APP, WM_QUIT,
};

/// Thread message that only wakes a worker; it carries no data.
const WAKE_MESSAGE: u32 = WM_APP + 0x3F7;
/// Polling fallback when the dispatcher thread cannot be started.
const FALLBACK_POLL_INTERVAL: Duration = Duration::from_millis(50);
const MAX_MESSAGES_PER_TURN: usize = 64;

/// Worker side of the request pool.
#[derive(Clone)]
pub(super) struct WorkQueue {
    receiver: Receiver<FileOperationRequest>,
    /// Thread ids to wake for new work; `None` selects the polling fallback.
    waiters: Option<Arc<Mutex<Vec<u32>>>>,
}

impl WorkQueue {
    /// Starts the dispatcher that forwards `source` requests and wakes workers.
    pub(super) fn start(source: Arc<Receiver<FileOperationRequest>>) -> Self {
        let (sender, receiver) = crossbeam_channel::unbounded();
        let waiters = Arc::new(Mutex::new(Vec::new()));
        let dispatch_waiters = Arc::clone(&waiters);
        let dispatch_source = Arc::clone(&source);
        let spawned = crate::spawn_named("file-op-dispatch", move || {
            while let Ok(request) = dispatch_source.recv() {
                if sender.send(request).is_err() {
                    break;
                }
                wake_all(&dispatch_waiters);
            }
            // Closing the queue makes every worker's next check return None.
            drop(sender);
            wake_all(&dispatch_waiters);
        });
        match spawned {
            Ok(_) => Self {
                receiver,
                waiters: Some(waiters),
            },
            Err(error) => {
                log::error!(
                    "[FileOpWorker] failed to spawn dispatcher, falling back to polling: {error}"
                );
                Self {
                    receiver: (*source).clone(),
                    waiters: None,
                }
            }
        }
    }

    /// Registers the calling worker thread for wake messages. Creates its
    /// message queue first: thread messages posted before that are dropped.
    pub(super) fn register_current_thread(&self) {
        let Some(waiters) = &self.waiters else {
            return;
        };
        let mut message = MSG::default();
        let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE) };
        waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(unsafe { GetCurrentThreadId() });
    }

    /// Blocks until a request arrives, serving the thread's message queue
    /// meanwhile. Returns `None` once the request channel is closed or on
    /// `WM_QUIT`.
    pub(super) fn receive(&self) -> Option<FileOperationRequest> {
        if self.waiters.is_none() {
            return self.receive_polling();
        }
        loop {
            match self.receiver.try_recv() {
                Ok(request) => return Some(request),
                Err(TryRecvError::Disconnected) => return None,
                Err(TryRecvError::Empty) => {}
            }
            let mut message = MSG::default();
            match unsafe { GetMessageW(&mut message, None, 0, 0) }.0 {
                0 => return None, // WM_QUIT
                -1 => return self.receive_polling(),
                _ => {}
            }
            if message.message == WAKE_MESSAGE && message.hwnd.is_invalid() {
                continue;
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    fn receive_polling(&self) -> Option<FileOperationRequest> {
        loop {
            let mut message = MSG::default();
            // A Shell window can keep posting messages. Bound each turn so queued
            // file requests and channel disconnection are still observed.
            for _ in 0..MAX_MESSAGES_PER_TURN {
                if !unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                    break;
                }
                if message.message == WM_QUIT {
                    return None;
                }
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            match self.receiver.recv_timeout(FALLBACK_POLL_INTERVAL) {
                Ok(request) => return Some(request),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

fn wake_all(waiters: &Mutex<Vec<u32>>) {
    let waiters = waiters
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for &thread_id in waiters.iter() {
        // A worker that already exited has no queue; ignoring is correct.
        let _ = unsafe { PostThreadMessageW(thread_id, WAKE_MESSAGE, WPARAM(0), LPARAM(0)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn request() -> FileOperationRequest {
        FileOperationRequest::CreateShortcuts {
            paths: vec![],
            dest_folder: std::path::PathBuf::new(),
        }
    }

    #[test]
    fn worker_exits_when_the_request_channel_closes() {
        let (sender, receiver) = crossbeam_channel::unbounded();
        let queue = WorkQueue::start(Arc::new(receiver));
        let worker_queue = queue.clone();
        let worker = std::thread::spawn(move || {
            worker_queue.register_current_thread();
            worker_queue.receive().is_none()
        });
        drop(sender);
        assert!(worker.join().unwrap());
    }

    #[test]
    fn sleeping_worker_is_woken_for_new_work() {
        let (sender, receiver) = crossbeam_channel::unbounded();
        let queue = WorkQueue::start(Arc::new(receiver));
        let (registered_tx, registered_rx) = std::sync::mpsc::channel();
        let worker_queue = queue.clone();
        let worker = std::thread::spawn(move || {
            worker_queue.register_current_thread();
            registered_tx.send(()).unwrap();
            worker_queue.receive()
        });
        registered_rx.recv().unwrap();
        // Let the worker block in GetMessageW before the request arrives.
        std::thread::sleep(Duration::from_millis(100));
        let sent_at = Instant::now();
        sender.send(request()).unwrap();
        assert!(matches!(
            worker.join().unwrap(),
            Some(FileOperationRequest::CreateShortcuts { .. })
        ));
        assert!(sent_at.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn work_queued_before_registration_is_not_missed() {
        let (sender, receiver) = crossbeam_channel::unbounded();
        let queue = WorkQueue::start(Arc::new(receiver));
        sender.send(request()).unwrap();
        // Give the dispatcher time to forward it while no worker is registered.
        std::thread::sleep(Duration::from_millis(100));
        let worker_queue = queue.clone();
        let worker = std::thread::spawn(move || {
            worker_queue.register_current_thread();
            worker_queue.receive()
        });
        assert!(worker.join().unwrap().is_some());
    }

    #[test]
    fn each_request_is_delivered_to_exactly_one_worker() {
        let (sender, receiver) = crossbeam_channel::unbounded();
        let queue = WorkQueue::start(Arc::new(receiver));
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        for _ in 0..3 {
            let worker_queue = queue.clone();
            let done_tx = done_tx.clone();
            std::thread::spawn(move || {
                worker_queue.register_current_thread();
                while worker_queue.receive().is_some() {
                    done_tx.send(()).unwrap();
                }
            });
        }
        drop(done_tx);
        for _ in 0..20 {
            sender.send(request()).unwrap();
        }
        drop(sender);
        assert_eq!(done_rx.iter().count(), 20);
    }

    #[test]
    fn shell_messages_are_dispatched_while_waiting() {
        use windows::Win32::UI::WindowsAndMessaging::WM_APP;

        const TEST_MESSAGE: u32 = WM_APP + 0x321;
        let (sender, receiver) = crossbeam_channel::unbounded();
        let queue = WorkQueue::start(Arc::new(receiver));
        let worker_queue = queue.clone();
        let (registered_tx, registered_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            worker_queue.register_current_thread();
            registered_tx.send(unsafe { GetCurrentThreadId() }).unwrap();
            let request = worker_queue.receive();
            let mut message = MSG::default();
            let leftover =
                unsafe { PeekMessageW(&mut message, None, TEST_MESSAGE, TEST_MESSAGE, PM_REMOVE) }
                    .as_bool();
            (request.is_some(), leftover)
        });
        let worker_id = registered_rx.recv().unwrap();
        unsafe { PostThreadMessageW(worker_id, TEST_MESSAGE, WPARAM(0), LPARAM(0)) }.unwrap();
        std::thread::sleep(Duration::from_millis(100));
        sender.send(request()).unwrap();
        let (got_request, leftover) = worker.join().unwrap();
        assert!(got_request);
        assert!(!leftover, "messages that arrive while idle must be pumped");
    }
}
