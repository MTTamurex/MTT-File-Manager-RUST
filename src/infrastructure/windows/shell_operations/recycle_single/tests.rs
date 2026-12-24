use super::*;
use windows::Win32::Foundation::S_FALSE;

fn sink(status: &Arc<Status>, check: Option<Guard>) -> IFileOperationProgressSink {
    Sink {
        status: status.clone(),
        check,
    }
    .into()
}

fn shell_item(path: &Path) -> IShellItem {
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.unwrap()
}

#[test]
fn cleanup_recycle_requires_a_completed_callback_and_a_missing_source() {
    let _com = crate::infrastructure::windows::ComScope::sta();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("file.tmp");
    let target = root.path().join("other.tmp");
    std::fs::write(&target, b"data").unwrap();
    let recycled = shell_item(&target);
    for code in [
        S_FALSE,
        COPYENGINE_S_USER_IGNORED,
        COPYENGINE_S_PENDING,
        COPYENGINE_S_PENDING_DELETE,
        COPYENGINE_S_USER_RETRY,
        COPYENGINE_S_NOT_HANDLED,
        E_ABORT,
    ] {
        let status = Arc::new(Status::default());
        let callback = sink(&status, None);
        unsafe { callback.PostDeleteItem(0, None, code, &recycled) }.unwrap();
        assert!(status.finish(&path, Ok(())).is_err());
    }

    std::fs::write(&path, b"data").unwrap();
    let status = Arc::new(Status::default());
    let callback = sink(&status, None);
    unsafe { callback.PostDeleteItem(0, None, COPYENGINE_S_DONT_PROCESS_CHILDREN, &recycled) }
        .unwrap();
    assert!(status.finish(&path, Ok(())).is_err());
    // Simulate publication without putting test data in the user's Recycle Bin.
    std::fs::rename(&path, root.path().join("moved.tmp")).unwrap();
    assert!(status.finish(&path, Ok(())).is_ok());
    assert!(status.finish(&path, Err(E_ABORT.into())).is_ok());
    assert!(Status::default().finish(&path, Ok(())).is_err());
}

#[test]
fn cleanup_recycle_needs_a_destination_in_the_bin() {
    let _com = crate::infrastructure::windows::ComScope::sta();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("missing.tmp");
    let status = Arc::new(Status::default());
    let callback = sink(&status, None);
    unsafe { callback.PostDeleteItem(0, None, HRESULT(0), None) }.unwrap();
    assert!(status.finish(&path, Ok(())).is_err());
}

#[test]
fn a_callback_for_another_item_cannot_confirm_the_reviewed_root() {
    let _com = crate::infrastructure::windows::ComScope::sta();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("folder");
    std::fs::create_dir(&path).unwrap();
    let child = path.join("file.tmp");
    std::fs::write(&child, b"data").unwrap();
    let source = shell_item(&path);
    let other = shell_item(&child);
    let status = Arc::new(Status::default());
    let callback = sink(&status, Some(Box::new(|_| true)));
    let flags = TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32;
    unsafe { callback.PreDeleteItem(flags, &source) }.unwrap();
    let target = root.path().join("moved");
    std::fs::rename(&path, &target).unwrap();
    let recycled = shell_item(&target);
    unsafe { callback.PostDeleteItem(flags, &other, HRESULT(0), &recycled) }.unwrap();
    assert!(status.finish(&path, Ok(())).is_err());
    unsafe { callback.PostDeleteItem(flags, &source, HRESULT(0), &recycled) }.unwrap();
    assert!(status.finish(&path, Ok(())).is_ok());
}

#[test]
fn cleanup_recycle_recognizes_unavailable_bin_errors() {
    let _com = crate::infrastructure::windows::ComScope::sta();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("file.tmp");
    for code in [
        COPYENGINE_E_RECYCLE_SIZE_TOO_BIG,
        COPYENGINE_E_RECYCLE_FORCE_NUKE,
    ] {
        let status = Arc::new(Status::default());
        let callback = sink(&status, None);
        unsafe { callback.PostDeleteItem(0, None, code, None) }.unwrap();
        assert!(matches!(
            status.finish(&path, Ok(())),
            Err(RecycleSingleError::NotRecyclable)
        ));
    }
}

#[test]
fn cleanup_recycle_refuses_permanent_fallback_and_rechecks_the_resolved_item() {
    let _com = crate::infrastructure::windows::ComScope::sta();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("file.tmp");
    std::fs::write(&path, b"data").unwrap();
    let item = shell_item(&path);
    let status = Arc::new(Status::default());
    let callback = sink(&status, None);
    assert!(unsafe { callback.PreDeleteItem(0, &item) }.is_err());
    assert!(matches!(
        status.finish(&path, Ok(())),
        Err(RecycleSingleError::NotRecyclable)
    ));

    let flags = TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32;
    for allow in [false, true] {
        let status = Arc::new(Status::default());
        let expected = path.clone();
        let callback = sink(
            &status,
            Some(Box::new(move |actual| allow && actual == expected)),
        );
        assert!(unsafe { callback.PreDeleteItem(flags, None) }.is_err());
        assert_eq!(
            unsafe { callback.PreDeleteItem(flags, &item) }.is_ok(),
            allow
        );
    }
    assert_eq!(std::fs::read(path).unwrap(), b"data");
}
