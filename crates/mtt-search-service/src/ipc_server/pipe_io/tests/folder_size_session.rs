//! Exercise negotiated connections through the production handler and watchdog.

use std::io::{Read, Write};

use mtt_search_protocol::{
    encode_message, SearchRequest, SearchResponse, FOLDER_SIZE_SESSION_UNAVAILABLE,
    MAX_FOLDER_SIZE_REQUESTS,
};

use super::super::super::connection_lifecycle::ConnectionOutcome;
use super::endpoint_acl::DenyRead;
use super::endpoint_fixture::{receive, EndpointFixture, SCOPE_CACHE};
use super::fixture::Connection;
use super::lifecycle_worker::LifecycleWorker;
use super::restricted_token::without_admin_rights;
use crate::ipc_authorization::ClientIdentityError;

pub(super) struct Session {
    connection: Connection,
    task: LifecycleWorker,
}

impl Session {
    pub(super) fn open(fixture: &EndpointFixture) -> Self {
        Self::with_identity(fixture, || Ok(()))
    }

    fn with_identity(
        fixture: &EndpointFixture,
        identity: impl FnMut() -> Result<(), ClientIdentityError> + Send + 'static,
    ) -> Self {
        let (mut connection, task) =
            fixture.start(SearchRequest::OpenFolderSizeSession, Some(identity), false);
        assert!(matches!(
            receive(&mut connection),
            SearchResponse::FolderSizeSessionReady
        ));
        Self { connection, task }
    }

    pub(super) fn request(&mut self, request: SearchRequest) -> SearchResponse {
        without_admin_rights(|| {
            self.connection
                .client
                .write_all(&encode_message(&request).unwrap())
                .unwrap()
        });
        receive(&mut self.connection)
    }

    pub(super) fn close(self) {
        drop(self.connection);
        assert_eq!(self.task.wait(), ConnectionOutcome::Finished);
    }

    fn expect_disconnect(mut self) {
        assert_eq!(self.task.wait(), ConnectionOutcome::Finished);
        assert!(self.connection.client.read_exact(&mut [0; 1]).is_err());
    }
}

fn single(fixture: &EndpointFixture) -> SearchRequest {
    SearchRequest::FolderSize {
        path: fixture.path("restricted"),
    }
}

fn batch(fixture: &EndpointFixture) -> SearchRequest {
    SearchRequest::FolderSizeBatch {
        parent: fixture.root.path().to_str().unwrap().into(),
        names: vec!["restricted".into()],
    }
}

#[test]
fn only_verified_clients_can_start_sessions() {
    let fixture = EndpointFixture::new();
    assert!(matches!(
        fixture.request(SearchRequest::OpenFolderSizeSession),
        SearchResponse::Error(error) if error == "Authorization failed"
    ));
    assert!(matches!(
        fixture.request_with_unavailable_identity(SearchRequest::OpenFolderSizeSession),
        SearchResponse::Error(error) if error == FOLDER_SIZE_SESSION_UNAVAILABLE
    ));
}

#[test]
fn consecutive_batches_and_singles_observe_new_permissions_and_journal_state() {
    let fixture = EndpointFixture::new();
    let _scope = SCOPE_CACHE.write();
    assert!(matches!(
        fixture.wait_for_scope(|| single(&fixture), Ok(())),
        SearchResponse::FolderSize { total_size: 53, .. }
    ));
    let mut session = Session::open(&fixture);
    assert!(matches!(session.request(batch(&fixture)),
        SearchResponse::FolderSizeBatch(slots) if slots[0].is_some_and(|size| size.bytes == 53)));
    let _deny = DenyRead::new(&fixture.root, "restricted");
    assert!(matches!(session.request(single(&fixture)),
        SearchResponse::Error(error) if error == "Access denied"));
    assert!(matches!(session.request(batch(&fixture)),
        SearchResponse::FolderSizeBatch(slots) if slots == [None]));
    fixture.index.write().journal_refresh_in_progress = true;
    assert!(matches!(session.request(batch(&fixture)),
        SearchResponse::Error(error) if error == "Index refresh pending"));
    session.close();
}

#[test]
fn identity_loss_closes_only_the_affected_session() {
    let fixture = EndpointFixture::new();
    fixture.index.write().journal_refresh_in_progress = true;
    for error in [
        ClientIdentityError::Unavailable("unavailable".into()),
        ClientIdentityError::Rejected("rejected".into()),
    ] {
        let mut identities = [Ok(()), Ok(()), Err(error)].into_iter();
        let mut first = Session::with_identity(&fixture, move || identities.next().unwrap());
        let mut second = Session::open(&fixture);
        assert!(matches!(first.request(batch(&fixture)),
            SearchResponse::Error(error) if error == "Index refresh pending"));
        assert!(matches!(first.request(single(&fixture)),
            SearchResponse::Error(error) if error == "Authorization failed"));
        first.expect_disconnect();
        assert!(matches!(second.request(single(&fixture)),
            SearchResponse::Error(error) if error == "Index refresh pending"));
        second.close();
    }
}

#[test]
fn unrelated_commands_and_invalid_queries_end_the_session() {
    let fixture = EndpointFixture::new();
    for request in [
        SearchRequest::Ping,
        SearchRequest::OpenFolderSizeSession,
        SearchRequest::FolderSize {
            path: String::new(),
        },
        SearchRequest::FolderSizeBatch {
            parent: fixture.path("restricted"),
            names: vec!["..".into()],
        },
    ] {
        let mut session = Session::open(&fixture);
        assert!(matches!(session.request(request),
            SearchResponse::Error(error) if error == "Invalid request"));
        session.expect_disconnect();
    }
}

#[test]
fn idle_partial_and_oversized_frames_release_the_client_slot() {
    let fixture = EndpointFixture::new();
    let frame = encode_message(&single(&fixture)).unwrap();
    for bytes in [
        &frame[..0],
        &frame[..2],
        &frame[..6],
        &u32::MAX.to_le_bytes(),
    ] {
        let mut session = Session::open(&fixture);
        session.connection.client.write_all(bytes).unwrap();
        session.expect_disconnect();
    }
}

#[test]
fn errors_count_towards_the_session_limit() {
    let fixture = EndpointFixture::new();
    fixture.index.write().journal_refresh_in_progress = true;
    let mut session = Session::open(&fixture);
    for _ in 0..MAX_FOLDER_SIZE_REQUESTS {
        assert!(matches!(session.request(single(&fixture)),
            SearchResponse::Error(error) if error == "Index refresh pending"));
    }
    session.expect_disconnect();
}
