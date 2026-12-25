//! Limits a folder-size answer to what the pipe client may list.

use std::fs::File;

use windows::Win32::Foundation::HANDLE;

use crate::access_scope::{
    self, ClientScope, ClientToken, DirAccess, DirectoryUse, RestrictedDirs,
};
use crate::volume_indices::VolumeIndexHandle;

use super::live_directory::{Listing, LiveDirectory, ACCESS_DENIED};

pub(super) struct FolderSizeScope<'a> {
    pub(super) client: ClientToken,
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
        self.single(frn, DirectoryUse::Single)
    }

    pub(super) fn check_empty(&self, frn: u64) -> Result<(), &'static str> {
        self.single(frn, DirectoryUse::Empty).map(|_| ())
    }

    pub(super) fn excluded_for_live_frn(
        &self,
        live: LiveDirectory,
    ) -> Result<Option<RestrictedDirs>, &'static str> {
        if live.listing == Listing::Empty {
            // Only the root needs authorization when no totals will be read.
            return self.single(live.frn, DirectoryUse::Empty);
        }
        self.single(live.frn, DirectoryUse::UnresolvedPath)
    }

    fn single(
        &self,
        frn: u64,
        usage: DirectoryUse,
    ) -> Result<Option<RestrictedDirs>, &'static str> {
        // The individual handler already verified the live path for elevated clients.
        if matches!(self.scope, ClientScope::Full) {
            return Ok(None);
        }
        self.open(frn, usage).map(|(_, excluded)| excluded)
    }

    pub(super) fn open_batch_parent(
        &self,
        frn: u64,
    ) -> Result<(File, Option<RestrictedDirs>), &'static str> {
        self.open(frn, DirectoryUse::BatchParent)
    }

    fn open(
        &self,
        frn: u64,
        usage: DirectoryUse,
    ) -> Result<(File, Option<RestrictedDirs>), &'static str> {
        match access_scope::dir_access(
            &self.client,
            &self.scope,
            self.handle,
            frn,
            self.path,
            usage,
        )? {
            DirAccess::Visible(file, excluded) => Ok((file, excluded)),
            DirAccess::Denied => Err(ACCESS_DENIED),
        }
    }
}
