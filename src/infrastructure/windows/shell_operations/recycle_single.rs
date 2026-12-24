//! Recycles exactly one item and never destroys it.
//!
//! With `FOF_NOCONFIRMATION`, Shell silently deletes items permanently when
//! they cannot be recycled (too large, no Recycle Bin on the volume, path too
//! long). The progress sink here refuses such a delete before it happens,
//! mirroring the guard in `delete_engine::recycle` without its batch and
//! progress bookkeeping. Must run on a COM-initialized (STA) thread.

use super::transfer_tracking::{comparable_path, completed, item_path};
use crate::infrastructure::delete_engine::recycle::is_unavailable;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use windows::core::{implement, Interface, Ref, Result, HRESULT, PCWSTR};
use windows::Win32::Foundation::{E_ABORT, HWND};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::*;

/// Why a single-item recycle did not happen.
#[derive(Debug)]
pub enum RecycleSingleError {
    /// Shell could only have deleted the item permanently; nothing was done.
    NotRecyclable,
    /// The operation failed (locked item, access denied, …).
    Failed(HRESULT),
}

/// Moves `path` to the Recycle Bin, or refuses when that is not possible.
pub fn recycle_single_item(path: &Path, hwnd: HWND) -> std::result::Result<(), RecycleSingleError> {
    recycle(path, hwnd, None)
}

type Guard = Box<dyn Fn(&Path) -> bool + Send + Sync>;

/// Revalidate the item the Shell actually resolved, immediately before it
/// acts. The caller can also stop the operation during Shell preparation.
pub(crate) fn recycle_single_item_if(
    path: &Path,
    hwnd: HWND,
    check: impl Fn(&Path) -> bool + Send + Sync + 'static,
) -> std::result::Result<(), RecycleSingleError> {
    recycle(path, hwnd, Some(Box::new(check)))
}

#[derive(Default)]
struct Status {
    refused: AtomicBool,
    confirmed: AtomicBool,
    approved: OnceLock<(usize, String)>,
    failure: OnceLock<HRESULT>,
}

impl Status {
    /// A folder can generate child callbacks. Match the original Shell item
    /// even if its path can no longer be queried after the move.
    fn matches_approved(&self, item: Ref<IShellItem>) -> bool {
        let Some((key, expected)) = self.approved.get() else {
            return false;
        };
        item.as_ref()
            .is_some_and(|item| item.as_raw() as usize == *key)
            || item_path(item).is_some_and(|actual| comparable_path(&actual) == *expected)
    }

    fn finish(
        &self,
        path: &Path,
        result: Result<()>,
    ) -> std::result::Result<(), RecycleSingleError> {
        if self.refused.load(Ordering::Relaxed) {
            return Err(RecycleSingleError::NotRecyclable);
        }
        // PerformOperations can succeed when the Shell skipped the item.
        if self.confirmed.load(Ordering::Relaxed)
            && path
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(());
        }
        let code = self
            .failure
            .get()
            .copied()
            .or_else(|| result.err().map(|error| error.code()))
            .unwrap_or(E_ABORT);
        if is_unavailable(code) {
            Err(RecycleSingleError::NotRecyclable)
        } else {
            Err(RecycleSingleError::Failed(code))
        }
    }
}

fn recycle(
    path: &Path,
    hwnd: HWND,
    check: Option<Guard>,
) -> std::result::Result<(), RecycleSingleError> {
    let status = Arc::new(Status::default());
    let sink: IFileOperationProgressSink = Sink {
        status: status.clone(),
        check,
    }
    .into();
    let result = unsafe { perform(path, hwnd, &sink) };
    status.finish(path, result)
}

unsafe fn perform(path: &Path, hwnd: HWND, sink: &IFileOperationProgressSink) -> Result<()> {
    let shell: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
    shell.SetOwnerWindow(hwnd)?;
    shell.SetOperationFlags(
        FOF_SILENT
            | FOF_NOCONFIRMATION
            | FOF_NOERRORUI
            | FOFX_EARLYFAILURE
            | FOFX_RECYCLEONDELETE
            | FOF_NO_CONNECTED_ELEMENTS,
    )?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)?;
    shell.DeleteItem(&item, sink)?;
    shell.PerformOperations()?;
    if shell.GetAnyOperationsAborted()?.as_bool() {
        return Err(E_ABORT.into());
    }
    Ok(())
}

#[implement(IFileOperationProgressSink)]
struct Sink {
    status: Arc<Status>,
    check: Option<Guard>,
}

#[allow(non_snake_case, unused_variables)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, hrresult: HRESULT) -> Result<()> {
        if hrresult.is_err() {
            let _ = self.status.failure.set(hrresult);
        }
        Ok(())
    }
    fn PreDeleteItem(&self, dwflags: u32, psiitem: Ref<IShellItem>) -> Result<()> {
        // Shell sets the recycle flag per item; without it the delete would
        // be permanent.
        if dwflags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.status.refused.store(true, Ordering::Relaxed);
            return Err(E_ABORT.into());
        }
        if let Some(check) = &self.check {
            let key = psiitem.as_ref().ok_or(E_ABORT)?.as_raw() as usize;
            let actual = item_path(psiitem).ok_or(E_ABORT)?;
            if !check(&actual) {
                return Err(E_ABORT.into());
            }
            self.status
                .approved
                .set((key, comparable_path(&actual)))
                .map_err(|_| E_ABORT)?;
        }
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        hrdelete: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> Result<()> {
        // A null destination means the callback did not report a bin entry.
        if completed(hrdelete)
            && psinewlycreated.as_ref().is_some()
            && (self.check.is_none() || self.status.matches_approved(psiitem))
        {
            self.status.confirmed.store(true, Ordering::Relaxed);
        } else if hrdelete.is_err() {
            let _ = self.status.failure.set(hrdelete);
        }
        Ok(())
    }
    fn UpdateProgress(&self, iworktotal: u32, iworksofar: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostRenameItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psznewname: &PCWSTR,
        hrrename: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostMoveItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
        hrmove: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostCopyItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
        hrcopy: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(
        &self,
        dwflags: u32,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Err(E_ABORT.into())
    }
    fn PostNewItem(
        &self,
        dwflags: u32,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
        psztemplatename: &PCWSTR,
        dwfileattributes: u32,
        hrnew: HRESULT,
        psinewitem: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
