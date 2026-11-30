use super::*;

#[test]
fn path_containment_is_case_insensitive_and_separator_aware() {
    let root = Path::new(r"C:\Program Files");
    assert!(path_is_same_or_descendant(
        Path::new(r"c:\PROGRAM FILES\MTT File Manager\service.exe"),
        root
    ));
    assert!(!path_is_same_or_descendant(
        Path::new(r"C:\Program Files Malicious\service.exe"),
        root
    ));
}

#[test]
fn trusted_program_files_known_folder_resolves() {
    let path = trusted_program_files_path().expect("Program Files Known Folder should resolve");
    assert!(path.is_absolute());
    assert!(path.is_dir());
}

#[test]
fn current_test_binary_is_rejected_outside_program_files() {
    if env_flag_enabled("MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL") {
        return;
    }
    let current = std::env::current_exe().expect("current test executable path");
    let error = validate_service_install_path(&current).unwrap_err();
    assert!(error.contains("target directory") || error.contains("outside the trusted"));
}

#[test]
fn reparse_point_is_rejected_when_symlink_creation_is_available() {
    use std::os::windows::fs::symlink_file;

    let directory = std::env::temp_dir().join(format!(
        "mtt-service-path-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_nanos()
    ));
    std::fs::create_dir(&directory).expect("temporary directory");
    let target = directory.join("target.exe");
    let link = directory.join("service.exe");
    std::fs::write(&target, b"test").expect("create symlink target");
    if symlink_file(&target, &link).is_err() {
        let _ = std::fs::remove_file(&target);
        let _ = std::fs::remove_dir(&directory);
        return;
    }

    let error = validate_not_reparse_point(&link).unwrap_err();
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_file(&target);
    let _ = std::fs::remove_dir(&directory);
    assert!(error.contains("reparse point"));
}
