use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{
    GetSecurityDescriptorLength, ImpersonateSelf, RevertToSelf, SecurityImpersonation,
    PSECURITY_DESCRIPTOR, TOKEN_QUERY,
};
use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

use super::*;

/// Self-relative descriptor bytes for an SDDL string.
fn sddl(text: PCWSTR) -> Vec<u8> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
        .unwrap();
        let len = GetSecurityDescriptorLength(descriptor) as usize;
        let bytes = std::slice::from_raw_parts(descriptor.0 as *const u8, len).to_vec();
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
        bytes
    }
}

/// An impersonation token of this process, as `AccessCheck` requires.
fn own_token<T>(check: impl FnOnce(HANDLE) -> T) -> T {
    unsafe {
        ImpersonateSelf(SecurityImpersonation).unwrap();
        let mut token = HANDLE::default();
        OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token).unwrap();
        RevertToSelf().unwrap();
        let result = check(token);
        let _ = CloseHandle(token);
        result
    }
}

#[test]
fn access_check_follows_the_descriptor() {
    // Owner/group: built-in administrators; Everyone may list / is denied.
    let open = sddl(w!("O:BAG:BAD:(A;;FA;;;WD)"));
    let denied = sddl(w!("O:BAG:BAD:(D;;FA;;;WD)(A;;FA;;;WD)"));
    own_token(|token| {
        assert_eq!(can_list(&open, token), Some(true));
        assert_eq!(can_list(&denied, token), Some(false));
    });
}

#[test]
fn reads_and_caches_a_directory_descriptor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap();
    assert!(!is_cached(0xFFFF_FFF0, 77));
    assert!(
        descriptor(0xFFFF_FFF0, 77, None).is_none(),
        "no path, not cached"
    );
    let first = descriptor(0xFFFF_FFF0, 77, Some(path)).expect("own temp dir is readable");
    assert!(is_cached(0xFFFF_FFF0, 77));
    let cached = descriptor(0xFFFF_FFF0, 77, None).expect("cached by id, no path needed");
    assert_eq!(first, cached);
    own_token(|token| assert_eq!(can_list(&first, token), Some(true)));
}
