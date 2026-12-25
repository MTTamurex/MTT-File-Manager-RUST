use super::*;

fn test_pipe(id: u128) -> String {
    format!(r"\\.\pipe\MTT.Test.Viewer.{id:032x}")
}

fn fixture() -> (Endpoint, String, OwnedHandle) {
    let endpoint = Endpoint::current(GraphicsBackend::Glow).unwrap();
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }.unwrap();
    let name = test_pipe(id.to_u128());
    let pipe = create_pipe(&name, &endpoint.sid).unwrap();
    (endpoint, name, pipe)
}

#[test]
fn account_session_and_backend_each_have_their_own_namespace() {
    let mut endpoint = Endpoint::current(GraphicsBackend::Glow).unwrap();
    let original = endpoint.pipe_name();
    endpoint.backend = GraphicsBackend::Vulkan;
    assert_ne!(original, endpoint.pipe_name());
    endpoint.backend = GraphicsBackend::Glow;
    endpoint.session ^= 1;
    assert_ne!(original, endpoint.pipe_name());
    endpoint.session ^= 1;
    endpoint.sid = "S-1-0-0".into();
    assert_ne!(original, endpoint.pipe_name());
}

#[test]
fn verified_server_receives_one_frame_and_rejects_a_second_instance() {
    let (endpoint, name, pipe) = fixture();
    assert!(create_pipe(&name, &endpoint.sid).is_err());
    let path = Path::new(r"C:\Folder\image 日本語.png");
    assert!(send_to(&name, &endpoint, path).unwrap());
    assert_eq!(
        read_message(pipe.as_raw(), Instant::now() + TIMEOUT).unwrap(),
        path
    );
}

#[test]
fn a_second_process_can_forward_a_full_frame_to_the_verified_viewer() {
    const PIPE_ID: &str = "MTT_VIEWER_TEST_PIPE_ID";
    let endpoint = Endpoint::current(GraphicsBackend::Glow).unwrap();
    let folder = "画像\\";
    let count = (MAX_MESSAGE_BYTES - r"C:\a.png".len()) / folder.len();
    let path = PathBuf::from(format!(r"C:\{}a.png", folder.repeat(count)));
    assert_eq!(path.to_str().unwrap().len(), MAX_MESSAGE_BYTES);
    if let Ok(id) = std::env::var(PIPE_ID) {
        let name = test_pipe(id.parse().unwrap());
        assert!(send_to(&name, &endpoint, &path).unwrap());
        return;
    }

    // A private name keeps this independent of any actual viewer on the desktop.
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }
        .unwrap()
        .to_u128();
    let pipe = create_pipe(&test_pipe(id), &endpoint.sid).unwrap();
    let module = module_path!().split_once("::").unwrap().1;
    let test =
        format!("{module}::a_second_process_can_forward_a_full_frame_to_the_verified_viewer");
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test])
        .env(PIPE_ID, id.to_string())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert_eq!(
        read_message(pipe.as_raw(), Instant::now() + TIMEOUT).unwrap(),
        path
    );
}

#[test]
fn unverified_account_or_session_receives_no_path_or_length() {
    for wrong_session in [true, false] {
        let (mut endpoint, name, pipe) = fixture();
        if wrong_session {
            endpoint.session ^= 1;
        } else {
            endpoint.sid = "S-1-0-0".into();
        }
        let error = send_to(&name, &endpoint, Path::new("image.png")).unwrap_err();
        assert!(error.contains("identity verification"), "{error}");
        let mut bytes = 0;
        let _ = unsafe { PeekNamedPipe(pipe.as_raw(), None, 0, None, Some(&mut bytes), None) };
        assert_eq!(bytes, 0);
    }
}

#[test]
fn malformed_requests_and_expired_io_are_rejected() {
    let (endpoint, name, pipe) = fixture();
    for invalid in ["", "file\0.png", &"x".repeat(MAX_MESSAGE_BYTES + 1)] {
        assert!(send_to(&name, &endpoint, Path::new(invalid)).is_err());
    }
    assert!(write_all(pipe.as_raw(), &[0], Instant::now()).is_err());
    assert!(read_message(pipe.as_raw(), Instant::now()).is_err());
}
