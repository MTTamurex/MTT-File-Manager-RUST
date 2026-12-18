//! One deadline for opening, negotiating and exchanging a folder-size query,
//! including any recovery on a replacement connection.

use std::time::{Duration, Instant};
use windows::Win32::Foundation::ERROR_SEM_TIMEOUT;

const CANCEL_INTERVAL_MS: u32 = 50;

pub(super) struct PipeBudget<'a> {
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
}

impl<'a> PipeBudget<'a> {
    pub(super) fn new(timeout: Duration, cancelled: &'a dyn Fn() -> bool) -> Self {
        Self {
            deadline: Instant::now() + timeout,
            cancelled,
        }
    }

    pub(super) fn check(&self) -> Result<(), String> {
        self.wait_ms().map(|_| ())
    }

    pub(super) fn wait_ms(&self) -> Result<u32, String> {
        if (self.cancelled)() {
            return Err("cancelled".into());
        }
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("Search service timeout waiting response".into());
        }
        // A zero wait means the server's default timeout to WaitNamedPipeW.
        Ok(left
            .as_nanos()
            .div_ceil(1_000_000)
            .min(CANCEL_INTERVAL_MS.into()) as u32)
    }

    pub(super) fn wait_busy(
        &self,
        mut max_ms: u32,
        mut wait: impl FnMut(u32) -> windows::core::Result<()>,
    ) -> Result<(), String> {
        while max_ms > 0 {
            let slice = self.wait_ms()?.min(max_ms);
            match wait(slice) {
                Err(error) if error.code() == ERROR_SEM_TIMEOUT.to_hresult() => max_ms -= slice,
                // Available, or disappeared: let CreateFileW decide.
                _ => break,
            }
        }
        self.check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_busy_pipe_checks_cancellation_between_waits() {
        let cancel = Cell::new(false);
        let cancelled = || cancel.get();
        let budget = PipeBudget::new(Duration::from_secs(1), &cancelled);
        let result = budget.wait_busy(150, |ms| {
            assert!((1..=50).contains(&ms));
            assert!(!cancel.replace(true));
            Err(windows::core::Error::from_hresult(
                ERROR_SEM_TIMEOUT.to_hresult(),
            ))
        });
        assert_eq!(result.unwrap_err(), "cancelled");
    }

    #[test]
    fn an_expired_budget_does_not_start_another_wait() {
        let budget = PipeBudget::new(Duration::ZERO, &|| false);
        let result = budget.wait_busy(150, |_| panic!("wait after expiry"));
        assert!(result.unwrap_err().starts_with("Search service timeout"));
    }
}
