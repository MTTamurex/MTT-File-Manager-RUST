//! Shell items for bin entries. Each bin directory is bound once and its
//! entries are parsed by name: parsing every full path again costs about ten
//! times as much per entry.
use crate::infrastructure::windows::recycle_bin::RecycleBinShellItem;
use std::collections::HashMap;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::{Result, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_INVALIDARG, HWND};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IShellFolder, SHBindToObject, SHCreateShellItem, SHParseDisplayName,
};

/// Lives on the worker's STA together with the items it creates.
#[derive(Default)]
pub(in super::super) struct ShellItems {
    bins: HashMap<PathBuf, BinFolder>,
}

impl ShellItems {
    pub(in super::super) fn create(&mut self, data: &Path) -> Result<RecycleBinShellItem> {
        let (Some(bin), Some(name)) = (data.parent(), data.file_name()) else {
            return Err(E_INVALIDARG.into());
        };
        let bin = match self.bins.entry(bin.to_path_buf()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => entry.insert(BinFolder::bind(bin)?),
        };
        let mut name: Vec<u16> = name.encode_wide().chain(Some(0)).collect();
        let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: `name` is NUL-terminated and outlives the call; `child` is
        // freed below whatever happens to the item.
        unsafe {
            bin.folder.ParseDisplayName(
                HWND::default(),
                None,
                PWSTR(name.as_mut_ptr()),
                None,
                &mut child,
                std::ptr::null_mut(),
            )?;
            let item = SHCreateShellItem(Some(bin.pidl), Some(&bin.folder), child);
            CoTaskMemFree(Some(child.cast()));
            Ok(RecycleBinShellItem { item: item? })
        }
    }
}

struct BinFolder {
    pidl: *mut ITEMIDLIST,
    folder: IShellFolder,
}

impl BinFolder {
    fn bind(bin: &Path) -> Result<Self> {
        let path: Vec<u16> = bin.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        // SAFETY: `path` is NUL-terminated and outlives the call; the PIDL is
        // owned by the returned value or freed on failure.
        unsafe {
            SHParseDisplayName(PCWSTR(path.as_ptr()), None, &mut pidl, 0, None)?;
            match SHBindToObject(None, pidl, None) {
                Ok(folder) => Ok(Self { pidl, folder }),
                Err(error) => {
                    CoTaskMemFree(Some(pidl.cast()));
                    Err(error)
                }
            }
        }
    }
}

impl Drop for BinFolder {
    fn drop(&mut self) {
        // SAFETY: allocated by SHParseDisplayName and owned by this value.
        unsafe { CoTaskMemFree(Some(self.pidl.cast())) };
    }
}
