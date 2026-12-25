//! The pipe client's access token: who is asking, and whether it is an
//! elevated administrator.

use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    CheckTokenMembership, CreateWellKnownSid, GetTokenInformation, IsTokenRestricted,
    TokenIsAppContainer, TokenStatistics, WinBuiltinAdministratorsSid, PSID, SECURITY_MAX_SID_SIZE,
    TOKEN_IMPERSONATE, TOKEN_QUERY, TOKEN_STATISTICS,
};
use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken, SetThreadToken};

use crate::ipc_authorization::PipeImpersonationGuard;

struct OwnedToken(HANDLE);

impl Drop for OwnedToken {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

// SAFETY: a token handle may be used from any thread; it is only read.
unsafe impl Send for OwnedToken {}
unsafe impl Sync for OwnedToken {}

/// Two tokens from one logon can have different enabled groups, privileges
/// or restricting SIDs. ModifiedId follows changes to the security context;
/// TokenId would also change on routine pipe impersonation.
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) struct ClientKey {
    pub(crate) logon_id: u64,
    pub(crate) modified_id: u64,
    pub(crate) sandbox: u8,
    /// Administrators is enabled in the token (elevated).
    pub(crate) is_admin: bool,
}

/// Impersonation token of a connected client, shareable with worker threads.
#[derive(Clone)]
pub(crate) struct ClientToken {
    token: Arc<OwnedToken>,
    pub(crate) key: ClientKey,
}

impl ClientToken {
    pub(crate) fn from_pipe(pipe: HANDLE) -> Result<Self, String> {
        let _guard = PipeImpersonationGuard::new(pipe)?;
        let mut handle = HANDLE::default();
        unsafe {
            OpenThreadToken(
                GetCurrentThread(),
                TOKEN_QUERY | TOKEN_IMPERSONATE,
                true,
                &mut handle,
            )
        }
        .map_err(|error| format!("OpenThreadToken failed: {error}"))?;
        let token = OwnedToken(handle);
        Ok(Self {
            key: client_key(token.0)?,
            token: Arc::new(token),
        })
    }

    pub(crate) fn handle(&self) -> HANDLE {
        self.token.0
    }

    /// Run `operation` on the current thread as the client.
    pub(crate) fn run_as<T>(&self, operation: impl FnOnce() -> T) -> Result<T, String> {
        struct Revert;
        impl Drop for Revert {
            fn drop(&mut self) {
                unsafe {
                    let _ = SetThreadToken(None, None);
                }
            }
        }

        unsafe { SetThreadToken(None, Some(self.token.0)) }
            .map_err(|error| format!("SetThreadToken failed: {error}"))?;
        let _revert = Revert;
        Ok(operation())
    }
}

fn client_key(token: HANDLE) -> Result<ClientKey, String> {
    let mut stats = TOKEN_STATISTICS::default();
    let mut returned = 0u32;
    unsafe {
        GetTokenInformation(
            token,
            TokenStatistics,
            Some(&mut stats as *mut TOKEN_STATISTICS as *mut _),
            std::mem::size_of::<TOKEN_STATISTICS>() as u32,
            &mut returned,
        )
    }
    .map_err(|error| format!("GetTokenInformation(TokenStatistics) failed: {error}"))?;
    let id = |luid: windows::Win32::Foundation::LUID| {
        (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart)
    };
    Ok(ClientKey {
        logon_id: id(stats.AuthenticationId),
        modified_id: id(stats.ModifiedId),
        sandbox: sandbox(token)?,
        is_admin: is_admin(token)?,
    })
}

fn sandbox(token: HANDLE) -> Result<u8, String> {
    let restricted = unsafe { IsTokenRestricted(token) }.is_ok();
    let mut app_container = 0u32;
    let mut returned = 0u32;
    unsafe {
        GetTokenInformation(
            token,
            TokenIsAppContainer,
            Some(&mut app_container as *mut u32 as *mut _),
            std::mem::size_of::<u32>() as u32,
            &mut returned,
        )
    }
    .map_err(|error| format!("GetTokenInformation(TokenIsAppContainer) failed: {error}"))?;
    Ok(u8::from(restricted) | (u8::from(app_container != 0) << 1))
}

fn is_admin(token: HANDLE) -> Result<bool, String> {
    let mut sid = [0u8; SECURITY_MAX_SID_SIZE as usize];
    let mut sid_len = sid.len() as u32;
    let psid = PSID(sid.as_mut_ptr().cast());
    unsafe { CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(psid), &mut sid_len) }
        .map_err(|error| format!("CreateWellKnownSid failed: {error}"))?;
    let mut member = windows::core::BOOL::default();
    unsafe { CheckTokenMembership(Some(token), psid, &mut member) }
        .map_err(|error| format!("CheckTokenMembership failed: {error}"))?;
    Ok(member.as_bool())
}
