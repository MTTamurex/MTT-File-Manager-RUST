use super::*;

#[test]
fn a_disconnect_on_the_first_query_can_reconnect_only_once() {
    for recover in [true, false] {
        let client = FolderSizeClient::default();
        let mut pairs = Vec::new();
        let mut servers = Vec::new();
        for attempt in 0..2 {
            let pair = connect();
            pairs.push(pair.client);
            let mut server = pair.server;
            servers.push(std::thread::spawn(move || {
                assert!(matches!(
                    receive(&mut server),
                    SearchRequest::OpenFolderSizeSession
                ));
                send(&mut server, SearchResponse::FolderSizeSessionReady);
                assert!(matches!(
                    receive(&mut server),
                    SearchRequest::FolderSize { .. }
                ));
                if recover && attempt == 1 {
                    send(&mut server, reply());
                }
            }));
        }
        let mut pipes = pairs.into_iter();
        let response = client.exchange(request(), || false, |_| Ok(pipes.next().unwrap()));
        assert!(pipes.next().is_none());
        for server in servers {
            server.join().unwrap();
        }
        if recover {
            assert!(matches!(
                response,
                Ok(SearchResponse::FolderSize { total_size: 42, .. })
            ));
        } else {
            assert!(response.is_err());
            assert!(client.idle_time_left().is_none());
        }
    }
}

#[test]
fn cancellation_during_open_prevents_negotiation_and_path_delivery() {
    let client = FolderSizeClient::default();
    let mut pair = connect();
    let cancelled = Cell::new(false);
    let mut pipe = Some(pair.client);
    let result = client.exchange(
        request(),
        || cancelled.get(),
        |_| {
            cancelled.set(true);
            Ok(pipe.take().unwrap())
        },
    );
    assert_eq!(result.unwrap_err(), "cancelled");
    assert!(pair.server.read_exact(&mut [0; 1]).is_err());
    assert!(client.idle_time_left().is_none());
}

#[test]
fn switching_thread_tokens_retires_the_static_pipe_context() {
    use windows::Win32::Security::{ImpersonateSelf, RevertToSelf, SecurityImpersonation};

    struct Revert;
    impl Drop for Revert {
        fn drop(&mut self) {
            unsafe { RevertToSelf() }.unwrap();
        }
    }

    let (client, mut old) = connected();
    let original = TokenStamp::current().unwrap();
    unsafe { ImpersonateSelf(SecurityImpersonation) }.unwrap();
    let _revert = Revert;
    assert!(TokenStamp::current().is_some_and(|current| current != original));
    let mut replacement = connect();
    send(
        &mut replacement.server,
        SearchResponse::FolderSizeSessionReady,
    );
    send(&mut replacement.server, reply());
    let mut pipe = Some(replacement.client);
    client
        .exchange(request(), || false, |_| Ok(pipe.take().unwrap()))
        .unwrap();
    assert!(old.read_exact(&mut [0; 1]).is_err());
    assert!(matches!(
        receive(&mut replacement.server),
        SearchRequest::OpenFolderSizeSession
    ));
    assert!(matches!(
        receive(&mut replacement.server),
        SearchRequest::FolderSize { .. }
    ));
}
