//! Limits a folder-size answer to what the pipe client may list.

use windows::Win32::Foundation::HANDLE;

use crate::access_scope::{self, ClientScope, ClientToken, DirAccess, RestrictedDirs};
use crate::volume_indices::VolumeIndexHandle;

use super::live_directory::ACCESS_DENIED;

pub(super) struct FolderSizeScope<'a> {
    client: ClientToken,
    scope: ClientScope,
    handle: &'a VolumeIndexHandle,
    path: &'a str,
}

impl<'a> FolderSizeScope<'a> {
    pub(super) fn new(
        pipe: HANDLE,
        handle: &'a VolumeIndexHandle,
        drive: char,
        path: &'a str,
    ) -> Result<Self, &'static str> {
        let client = ClientToken::from_pipe(pipe).map_err(|error| {
            eprintln!("[FOLDER-SIZE] client token unavailable: {error}");
            "Authorization failed"
        })?;
        let scope = access_scope::scope_for_request(&client, handle, drive)?;
        Ok(Self {
            client,
            scope,
            handle,
            path,
        })
    }

    /// Directories whose contents must not be counted under `frn`, or
    /// `Access denied` when the client cannot list `frn` itself.
    pub(super) fn excluded_for(&self, frn: u64) -> Result<Option<RestrictedDirs>, &'static str> {
        match access_scope::dir_access(&self.client, &self.scope, self.handle, frn, self.path)? {
            DirAccess::Visible(excluded) => Ok(excluded),
            DirAccess::Denied => Err(ACCESS_DENIED),
        }
    }
}
