use super::*;
use crate::infrastructure::global_search::overlapped_pipe::fixture::connect;
use mtt_search_protocol::decode_message;
use std::fs::File;
use std::io::{Read, Write};

mod recovery;

fn request() -> SearchRequest {
    SearchRequest::FolderSize {
        path: r"X:\folder".into(),
    }
}

fn reply() -> SearchResponse {
    SearchResponse::FolderSize {
        path: r"X:\folder".into(),
        total_size: 42,
        file_count: 1,
        folder_count: 0,
    }
}

fn send(server: &mut File, response: SearchResponse) {
    server
        .write_all(&encode_message(&response).unwrap())
        .unwrap();
}

fn receive(server: &mut File) -> SearchRequest {
    let mut len = [0; 4];
    server.read_exact(&mut len).unwrap();
    let mut bytes = vec![0; u32::from_le_bytes(len) as usize];
    server.read_exact(&mut bytes).unwrap();
    decode_message(&bytes).unwrap()
}

fn connected() -> (FolderSizeClient, File) {
    let client = FolderSizeClient::default();
    let mut pair = connect();
    send(&mut pair.server, SearchResponse::FolderSizeSessionReady);
    send(&mut pair.server, reply());
    let mut pipe = Some(pair.client);
    client
        .exchange(request(), || false, |_| Ok(pipe.take().unwrap()))
        .unwrap();
    assert!(matches!(
        receive(&mut pair.server),
        SearchRequest::OpenFolderSizeSession
    ));
    assert!(matches!(
        receive(&mut pair.server),
        SearchRequest::FolderSize { .. }
    ));
    (client, pair.server)
}

impl FolderSizeClient {
    /// Exercise a consumer with a negotiated session on the local test pipe.
    /// Keep the server alive until all its replies have been read.
    pub(in crate::infrastructure) fn with_test_replies(
        replies: impl IntoIterator<Item = SearchResponse>,
    ) -> (Self, File) {
        let (client, mut server) = connected();
        for reply in replies {
            send(&mut server, reply);
        }
        (client, server)
    }
}

#[test]
fn batches_singles_and_retryable_errors_share_one_verified_connection() {
    let (client, mut server) = connected();
    send(
        &mut server,
        SearchResponse::Error("Index refresh pending".into()),
    );
    assert_eq!(
        client
            .exchange(request(), || false, |_| panic!("unexpected reconnect"))
            .unwrap_err(),
        "Index refresh pending"
    );
    assert!(matches!(
        receive(&mut server),
        SearchRequest::FolderSize { .. }
    ));
    send(
        &mut server,
        SearchResponse::FolderSizeBatch(vec![None, None]),
    );
    let batch = SearchRequest::FolderSizeBatch {
        parent: r"X:\".into(),
        names: vec!["first".into(), "second".into()],
    };
    assert!(matches!(
        client.exchange(batch, || false, |_| panic!("unexpected reconnect")),
        Ok(SearchResponse::FolderSizeBatch(slots)) if slots.len() == 2
    ));
    assert!(matches!(
        receive(&mut server),
        SearchRequest::FolderSizeBatch { .. }
    ));
    client.disconnect();
    assert_eq!(client.idle_time_left(), None);
}

#[test]
fn old_services_get_the_original_request_and_no_repeated_negotiation() {
    for reason in ["Invalid request", FOLDER_SIZE_SESSION_UNAVAILABLE] {
        let client = FolderSizeClient::default();
        let mut legacy = connect();
        send(&mut legacy.server, SearchResponse::Error(reason.into()));
        let mut first = connect();
        let mut second = connect();
        send(&mut first.server, reply());
        send(&mut second.server, reply());
        let mut pipes = [legacy.client, first.client, second.client].into_iter();
        for _ in 0..2 {
            client
                .exchange(request(), || false, |_| Ok(pipes.next().unwrap()))
                .unwrap();
            assert!(client.idle_time_left().is_none());
        }
        assert!(matches!(
            receive(&mut legacy.server),
            SearchRequest::OpenFolderSizeSession
        ));
        for mut server in [first.server, second.server] {
            assert!(matches!(
                receive(&mut server),
                SearchRequest::FolderSize { .. }
            ));
        }
        assert!(pipes.next().is_none());
        // A service upgrade can take effect without restarting this worker.
        client.legacy_until.set(Some(Instant::now()));
        let mut upgraded = connect();
        send(&mut upgraded.server, SearchResponse::FolderSizeSessionReady);
        send(&mut upgraded.server, reply());
        let mut pipe = Some(upgraded.client);
        client
            .exchange(request(), || false, |_| Ok(pipe.take().unwrap()))
            .unwrap();
        assert!(matches!(
            receive(&mut upgraded.server),
            SearchRequest::OpenFolderSizeSession
        ));
        assert!(client.idle_time_left().is_some());
    }
}

#[test]
fn rejected_opening_does_not_send_a_path_or_trigger_legacy_fallback() {
    let client = FolderSizeClient::default();
    let mut pair = connect();
    send(
        &mut pair.server,
        SearchResponse::Error("Authorization failed".into()),
    );
    let mut pipe = Some(pair.client);
    assert_eq!(
        client
            .exchange(request(), || false, |_| Ok(pipe.take().unwrap()))
            .unwrap_err(),
        "Authorization failed"
    );
    assert!(matches!(
        receive(&mut pair.server),
        SearchRequest::OpenFolderSizeSession
    ));
    assert!(pair.server.read_exact(&mut [0; 1]).is_err());
    assert!(client.legacy_until.get().is_none());
}

#[test]
fn cancellation_during_an_incomplete_reply_retires_the_connection() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (client, mut server) = connected();
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            assert!(matches!(
                receive(&mut server),
                SearchRequest::FolderSize { .. }
            ));
            server
                .write_all(&encode_message(&reply()).unwrap()[..6])
                .unwrap();
            cancel.store(true, Ordering::Release);
        });
        let result = client.exchange(
            request(),
            || cancel.load(Ordering::Acquire),
            |_| panic!("unexpected reconnect"),
        );
        assert_eq!(result.unwrap_err(), "cancelled");
    });
    assert!(client.idle_time_left().is_none());
    assert!(server.read_exact(&mut [0; 1]).is_err());
}

#[test]
fn a_broken_or_expired_session_opens_one_fresh_connection() {
    for expired in [false, true] {
        let (client, server) = connected();
        if expired {
            client.session.borrow_mut().as_mut().unwrap().idle_until = Instant::now();
        } else {
            drop(server);
        }
        let mut fresh = connect();
        send(&mut fresh.server, SearchResponse::FolderSizeSessionReady);
        send(&mut fresh.server, reply());
        let mut pipe = Some(fresh.client);
        client
            .exchange(request(), || false, |_| Ok(pipe.take().unwrap()))
            .unwrap();
        assert!(matches!(
            receive(&mut fresh.server),
            SearchRequest::OpenFolderSizeSession
        ));
        assert!(matches!(
            receive(&mut fresh.server),
            SearchRequest::FolderSize { .. }
        ));
    }
}

#[test]
fn a_partial_reply_from_a_disconnected_session_is_discarded_before_reconnecting() {
    let (client, mut old) = connected();
    let mut new = connect();
    send(&mut new.server, SearchResponse::FolderSizeSessionReady);
    send(&mut new.server, reply());
    let mut pipe = Some(new.client);
    let server = std::thread::spawn(move || {
        assert!(matches!(
            receive(&mut old),
            SearchRequest::FolderSize { .. }
        ));
        let stale = SearchResponse::Error("Access denied".into());
        old.write_all(&encode_message(&stale).unwrap()[..8])
            .unwrap();
    });
    let result = client.exchange(request(), || false, |_| Ok(pipe.take().unwrap()));
    server.join().unwrap();
    assert!(matches!(
        result,
        Ok(SearchResponse::FolderSize { total_size: 42, .. })
    ));
    assert!(matches!(
        receive(&mut new.server),
        SearchRequest::OpenFolderSizeSession
    ));
    assert!(matches!(
        receive(&mut new.server),
        SearchRequest::FolderSize { .. }
    ));
}

#[test]
fn a_failed_reconnect_returns_control_to_the_workers_retry_policy() {
    let (client, server) = connected();
    drop(server);
    let new = connect();
    drop(new.server);
    let mut pipe = Some(new.client);
    assert!(client
        .exchange(request(), || false, |_| Ok(pipe.take().unwrap()))
        .is_err());
    assert!(pipe.is_none());
    assert!(client.idle_time_left().is_none());
}

#[test]
fn session_rejection_does_not_retry_the_path() {
    for error in ["Authorization failed", "Invalid request"] {
        let (client, mut server) = connected();
        send(&mut server, SearchResponse::Error(error.into()));
        let result = client.exchange(request(), || false, |_| panic!("unexpected reconnect"));
        assert_eq!(result.unwrap_err(), error);
        assert!(client.idle_time_left().is_none());
        assert!(client.legacy_until.get().is_none());
    }
}

#[test]
fn an_invalid_frame_wrong_path_or_wrong_slot_count_is_never_reused() {
    for case in 0..3 {
        let (client, mut server) = connected();
        let query = match case {
            0 => {
                server.write_all(&u32::MAX.to_le_bytes()).unwrap();
                request()
            }
            1 => {
                send(&mut server, reply());
                SearchRequest::FolderSize {
                    path: r"X:\other".into(),
                }
            }
            _ => {
                send(&mut server, SearchResponse::FolderSizeBatch(vec![None]));
                SearchRequest::FolderSizeBatch {
                    parent: r"X:\".into(),
                    names: vec!["first".into(), "second".into()],
                }
            }
        };
        assert!(client
            .exchange(query, || false, |_| panic!("unexpected reconnect"))
            .is_err());
        assert!(client.idle_time_left().is_none());
    }
}

#[test]
fn the_client_releases_the_pipe_at_the_negotiated_limit() {
    let (client, mut server) = connected();
    for _ in 1..MAX_FOLDER_SIZE_REQUESTS {
        send(&mut server, reply());
        client
            .exchange(request(), || false, |_| panic!("unexpected reconnect"))
            .unwrap();
        assert!(matches!(
            receive(&mut server),
            SearchRequest::FolderSize { .. }
        ));
    }
    assert!(client.idle_time_left().is_none());
}

#[test]
fn a_request_refused_before_sending_keeps_the_verified_connection() {
    let (client, mut server) = connected();
    let invalid = SearchRequest::FolderSizeBatch {
        parent: r"X:\".into(),
        names: vec!["trailing.".into()],
    };
    assert!(client
        .exchange(invalid, || false, |_| panic!("unexpected reconnect"))
        .is_err());
    assert!(client
        .exchange(request(), || true, |_| panic!("unexpected reconnect"))
        .is_err());
    assert!(client.idle_time_left().is_some());
    send(&mut server, reply());
    client
        .exchange(request(), || false, |_| panic!("unexpected reconnect"))
        .unwrap();
    assert!(matches!(
        receive(&mut server),
        SearchRequest::FolderSize { .. }
    ));
}
