use super::{
    process::{Control, Process},
    protocol::{Frame, Operation, Output, Request},
    Error, HELPER_FLAG, REQUEST_TIMEOUT,
};
use crate::infrastructure::windows::MediaMetadata;
use crossbeam_channel::RecvTimeoutError;
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

/// Serial supervisor. Each instance owns an independent Job Object/process.
/// Public so the integration tests can select the real application executable.
pub struct Extractor {
    executable: PathBuf,
    pub(super) control: Arc<Control>,
    process: Option<Process>,
    next_id: u64,
    #[cfg(test)]
    test_command: Option<fn() -> Command>,
}

impl Extractor {
    pub fn new(executable: PathBuf) -> Self {
        Self {
            executable,
            control: Arc::default(),
            process: None,
            next_id: 0,
            #[cfg(test)]
            test_command: None,
        }
    }

    fn command(&self, operation: Operation) -> Result<Command, Error> {
        if !self.executable.is_absolute() {
            return Err(Error::Unavailable);
        }
        #[cfg(test)]
        if let Some(command) = self.test_command {
            return Ok(command());
        }
        let mut command = Command::new(&self.executable);
        let mut flags = CREATE_NO_WINDOW.0;
        if matches!(operation, Operation::Thumbnail(_)) {
            flags |= BELOW_NORMAL_PRIORITY_CLASS.0;
        }
        command.arg(HELPER_FLAG).creation_flags(flags);
        Ok(command)
    }

    pub fn extract(
        &mut self,
        path: &Path,
        max_side: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Frame, Error> {
        self.extract_until(path, max_side, cancelled, Instant::now() + REQUEST_TIMEOUT)
    }

    pub(super) fn extract_until(
        &mut self,
        path: &Path,
        max_side: u32,
        cancelled: &dyn Fn() -> bool,
        deadline: Instant,
    ) -> Result<Frame, Error> {
        let result = self.perform(path, Operation::Thumbnail(max_side), cancelled, deadline);
        if result.is_err() {
            // Never retry the same request automatically; the next request gets
            // a fresh process. Existing worker failure/backoff policy still applies.
            self.release_process();
        }
        match result? {
            Output::Frame(frame) => Ok(frame),
            _ => Err(Error::Transport),
        }
    }

    /// Use a dedicated one-shot helper so metadata never queues behind frame captures.
    /// Dropping its supervisor also interrupts native I/O on timeout or cancellation.
    pub fn probe_ts(
        self,
        path: &Path,
        cancelled: &dyn Fn() -> bool,
        timeout: Duration,
    ) -> Result<MediaMetadata, Error> {
        self.inspect_ts(path, cancelled, timeout, false, &|_| {})?
            .ok_or(Error::Helper(super::Failure::Decode))
    }

    /// Publish the packet signature before the optional native probe. Both
    /// requests use the same child and share a single wall-clock budget.
    pub(crate) fn inspect_ts(
        mut self,
        path: &Path,
        cancelled: &dyn Fn() -> bool,
        timeout: Duration,
        classify_only: bool,
        classified: &dyn Fn(bool),
    ) -> Result<Option<MediaMetadata>, Error> {
        let deadline = Instant::now() + timeout.min(REQUEST_TIMEOUT);
        let Output::Classification(video) =
            self.perform(path, Operation::TsClassify, cancelled, deadline)?
        else {
            return Err(Error::Transport);
        };
        classified(video);
        if !video || classify_only {
            return Ok(None);
        }
        match self.perform(path, Operation::TsMetadata, cancelled, deadline)? {
            Output::Metadata(info) => Ok(Some(info.into())),
            _ => Err(Error::Transport),
        }
    }

    fn perform(
        &mut self,
        path: &Path,
        operation: Operation,
        cancelled: &dyn Fn() -> bool,
        deadline: Instant,
    ) -> Result<Output, Error> {
        self.check(cancelled, deadline)?;
        let path = path
            .to_str()
            .filter(|_| path.is_absolute())
            .ok_or(Error::Decode)?;
        if self.process.is_none() {
            self.process = Some(
                Process::spawn(self.command(operation)?, self.control.clone())
                    .map_err(|_| Error::Unavailable)?,
            );
        }
        self.check(cancelled, deadline)?;
        self.next_id = self.next_id.checked_add(1).ok_or(Error::Unavailable)?;
        let response = self
            .process
            .as_ref()
            .unwrap()
            .request(Request {
                id: self.next_id,
                operation,
                budget_ms: deadline
                    .saturating_duration_since(Instant::now())
                    .as_millis()
                    .clamp(1, 15_000) as u32,
                path: path.into(),
            })
            .map_err(|_| Error::Transport)?;
        loop {
            self.check(cancelled, deadline)?;
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(20));
            match response.recv_timeout(wait) {
                Ok(Ok(result)) => {
                    self.check(cancelled, deadline)?;
                    return result.map_err(Error::Helper);
                }
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                    self.check(cancelled, deadline)?;
                    return Err(Error::Transport);
                }
                // A one-shot TS helper exits immediately after writing its
                // final reply. The IPC thread may still be draining that pipe.
                // Await its reply or EOF within the original deadline.
                Err(RecvTimeoutError::Timeout) => {
                    if matches!(operation, Operation::Thumbnail(_))
                        && self
                            .process
                            .as_mut()
                            .unwrap()
                            .exited()
                            .map_err(|_| Error::Transport)?
                    {
                        return Err(Error::Transport);
                    }
                }
            }
        }
    }

    fn check(&self, cancelled: &dyn Fn() -> bool, deadline: Instant) -> Result<(), Error> {
        if self.control.stopped() || cancelled() {
            return Err(Error::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout);
        }
        Ok(())
    }

    pub(super) fn release_process(&mut self) {
        // Dropping this owned child reaps it and its IPC worker. This is not
        // permanent service shutdown: a subsequent request can spawn normally.
        drop(self.process.take());
    }

    #[cfg(test)]
    pub(super) fn set_test_command(&mut self, command: fn() -> Command) {
        self.test_command = Some(command);
    }

    #[cfg(test)]
    pub(super) fn install_test_process(&mut self, command: Command) {
        drop(self.process.take());
        self.process = Some(Process::spawn(command, self.control.clone()).unwrap());
    }

    #[cfg(test)]
    pub(super) fn process_id(&self) -> Option<u32> {
        self.process.as_ref().map(Process::id)
    }
}
