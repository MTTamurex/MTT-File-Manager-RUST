//! Cancellable queries for the service's indexed NTFS totals.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::time::{Duration, Instant};

use mtt_search_protocol::{
    encode_message, FolderMeasurement, SearchRequest, SearchResponse,
    FOLDER_SIZE_SESSION_UNAVAILABLE, MAX_FOLDER_SIZE_REQUESTS,
};

use super::overlapped_pipe::{OverlappedPipe, PipeError};
use super::pipe_budget::PipeBudget;
use super::DEFAULT_MAX_RESPONSE_PAYLOAD;
use token::TokenStamp;

mod token;

const TIMEOUT: Duration = Duration::from_secs(8);
// Retire the pipe before the service's 250 ms idle and 10 s admission limits.
#[cfg(not(test))]
const IDLE: Duration = Duration::from_millis(150);
// Unit tests talk to local fixtures, not the service, and expire a session by
// setting its deadline directly. A wider window keeps a loaded machine from
// expiring one between two steps of a test.
#[cfg(test)]
const IDLE: Duration = Duration::from_secs(5);
const MAX_AGE: Duration = Duration::from_secs(8);
const LEGACY_RECHECK: Duration = Duration::from_secs(60);

struct Session {
    pipe: OverlappedPipe,
    token: TokenStamp,
    expires: Instant,
    idle_until: Instant,
    remaining: usize,
}

impl Session {
    fn deadline(&self) -> Instant {
        self.expires.min(self.idle_until)
    }
}

/// One per serial worker. Never share a pipe between the panel, list, or
/// other threads whose security context or cancellation may differ.
#[derive(Default)]
pub(crate) struct FolderSizeClient {
    session: RefCell<Option<Session>>,
    legacy_until: Cell<Option<Instant>>,
}

fn round_trip(
    pipe: &OverlappedPipe,
    message: &[u8],
    budget: &PipeBudget<'_>,
) -> Result<SearchResponse, PipeError> {
    pipe.write_all(message, budget)?;
    let response: SearchResponse = pipe.read_message(budget, DEFAULT_MAX_RESPONSE_PAYLOAD)?;
    response.validate()?;
    budget.check()?;
    Ok(response)
}

/// One-off callers (properties, reindexing probes, delete estimates) do not
/// need a session or the extra opening exchange.
pub fn folder_size(path: &Path, cancelled: impl Fn() -> bool) -> Result<(u64, u64, u64), String> {
    let budget = PipeBudget::new(TIMEOUT, &cancelled);
    budget.check()?;
    single(path, |request| {
        let message = encode_message(&request)?;
        round_trip(&OverlappedPipe::open(&budget)?, &message, &budget).map_err(String::from)
    })
}

fn single(
    path: &Path,
    exchange: impl FnOnce(SearchRequest) -> Result<SearchResponse, String>,
) -> Result<(u64, u64, u64), String> {
    let request = SearchRequest::FolderSize {
        path: path.to_string_lossy().into_owned(),
    };
    match exchange(request)? {
        SearchResponse::FolderSize {
            total_size,
            file_count,
            folder_count,
            path: returned,
        } if returned == path.to_string_lossy() => Ok((total_size, file_count, folder_count)),
        SearchResponse::Error(error) => Err(error),
        _ => Err("Unexpected response type".into()),
    }
}

impl FolderSizeClient {
    pub(crate) fn idle_time_left(&self) -> Option<Duration> {
        self.session
            .borrow()
            .as_ref()
            .map(|session| session.deadline().saturating_duration_since(Instant::now()))
    }

    pub(crate) fn disconnect(&self) {
        self.session.take();
    }

    pub(crate) fn folder_size(
        &self,
        path: &Path,
        cancelled: impl Fn() -> bool,
    ) -> Result<(u64, u64, u64), String> {
        single(path, |request| {
            self.exchange(request, cancelled, OverlappedPipe::open)
        })
    }

    pub(crate) fn folder_size_batch(
        &self,
        parent: &str,
        names: Vec<String>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<Option<FolderMeasurement>>, String> {
        let request = SearchRequest::FolderSizeBatch {
            parent: parent.into(),
            names,
        };
        match self.exchange(request, cancelled, OverlappedPipe::open)? {
            SearchResponse::FolderSizeBatch(slots) => Ok(slots),
            _ => Err("Unexpected folder size batch response".into()),
        }
    }

    fn exchange(
        &self,
        request: SearchRequest,
        cancelled: impl Fn() -> bool,
        mut open: impl FnMut(&PipeBudget<'_>) -> Result<OverlappedPipe, String>,
    ) -> Result<SearchResponse, String> {
        // Nothing has been written yet: a request refused here, or one
        // cancelled before sending, leaves the cached session intact.
        let budget = PipeBudget::new(TIMEOUT, &cancelled);
        budget.check()?;
        request.validate()?;
        let message = encode_message(&request)?;
        // A cancelled or partially consumed reply must never reach the next
        // job. Take ownership first, and put the pipe back only after validation.
        let mut cached = self.session.take();
        let mut open = || {
            budget.check()?;
            let result = open(&budget);
            budget.check()?;
            result
        };
        let mut retried = false;
        loop {
            let token = TokenStamp::current();
            let session = match cached
                .take()
                .filter(|s| Instant::now() < s.deadline() && Some(s.token) == token)
            {
                Some(session) => Some(session),
                None => self.negotiate(token, &budget, &mut open)?,
            };
            let Some(session) = session else {
                let response = round_trip(&open()?, &message, &budget)?;
                return self.finish(&request, response, None);
            };
            match round_trip(&session.pipe, &message, &budget) {
                Ok(response) => return self.finish(&request, response, Some(session)),
                // The service's idle timer starts at Ready, so even the first
                // query can lose its negotiated connection. Replay at most once.
                Err(PipeError::Disconnected(_)) if !retried => retried = true,
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn negotiate(
        &self,
        token: Option<TokenStamp>,
        budget: &PipeBudget<'_>,
        open: &mut impl FnMut() -> Result<OverlappedPipe, String>,
    ) -> Result<Option<Session>, String> {
        let Some(token) = token else {
            return Ok(None);
        };
        if self
            .legacy_until
            .get()
            .is_some_and(|end| Instant::now() < end)
        {
            return Ok(None);
        }
        let pipe = open()?;
        let started = Instant::now();
        let hello = encode_message(&SearchRequest::OpenFolderSizeSession)?;
        match round_trip(&pipe, &hello, budget)? {
            SearchResponse::FolderSizeSessionReady => Ok(Some(Session {
                pipe,
                token,
                expires: started + MAX_AGE,
                idle_until: started + IDLE,
                remaining: MAX_FOLDER_SIZE_REQUESTS,
            })),
            SearchResponse::Error(error)
                if error == "Invalid request" || error == FOLDER_SIZE_SESSION_UNAVAILABLE =>
            {
                self.legacy_until.set(Some(Instant::now() + LEGACY_RECHECK));
                Ok(None)
            }
            SearchResponse::Error(error) => Err(error),
            _ => Err("Unexpected folder size session response".into()),
        }
    }

    fn finish(
        &self,
        request: &SearchRequest,
        response: SearchResponse,
        session: Option<Session>,
    ) -> Result<SearchResponse, String> {
        match (request, &response) {
            (
                SearchRequest::FolderSize { path },
                SearchResponse::FolderSize { path: actual, .. },
            ) if path == actual => {}
            (
                SearchRequest::FolderSizeBatch { names, .. },
                SearchResponse::FolderSizeBatch(slots),
            ) if names.len() == slots.len() => {}
            (_, SearchResponse::Error(error))
                if matches!(error.as_str(), "Authorization failed" | "Invalid request") =>
            {
                return Err(error.clone());
            }
            (_, SearchResponse::Error(_)) => {}
            _ => return Err("Unexpected folder size response".into()),
        }
        if let Some(mut session) = session {
            session.remaining -= 1;
            session.idle_until = Instant::now() + IDLE;
            if session.remaining > 0 && Instant::now() < session.expires {
                self.session.replace(Some(session));
            }
        }
        match response {
            SearchResponse::Error(error) => Err(error),
            response => Ok(response),
        }
    }
}

#[cfg(test)]
mod tests;
