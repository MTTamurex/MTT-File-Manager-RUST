//! Local named pipes capture a static security context when opened. A worker
//! may reuse that connection only while its effective token is unchanged.

use std::os::windows::io::{FromRawHandle, OwnedHandle};

use windows::Win32::Foundation::{ERROR_NO_TOKEN, HANDLE, LUID};
use windows::Win32::Security::{
    GetTokenInformation, TokenStatistics, TOKEN_QUERY, TOKEN_STATISTICS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct TokenStamp {
    id: LUID,
    modified: LUID,
}

impl TokenStamp {
    pub(super) fn current() -> Option<Self> {
        let mut token = HANDLE::default();
        // Only ERROR_NO_TOKEN permits using the process token. A denied
        // thread-token query must force a fresh one-shot pipe instead.
        match unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token) } {
            Ok(()) => {}
            Err(error) if error.code() == ERROR_NO_TOKEN.to_hresult() => {
                unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.ok()?;
            }
            Err(_) => return None,
        }
        let _owner = unsafe { OwnedHandle::from_raw_handle(token.0) };
        let mut stats = TOKEN_STATISTICS::default();
        let mut returned = 0;
        unsafe {
            GetTokenInformation(
                token,
                TokenStatistics,
                Some(std::ptr::addr_of_mut!(stats).cast()),
                std::mem::size_of_val(&stats) as u32,
                &mut returned,
            )
        }
        .ok()?;
        Some(Self {
            id: stats.TokenId,
            modified: stats.ModifiedId,
        })
    }
}
