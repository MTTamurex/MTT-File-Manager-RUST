//! Recycles exactly one item and never destroys it.
//!
//! With `FOF_NOCONFIRMATION`, Shell silently deletes items permanently when
//! they cannot be recycled (too large, no Recycle Bin on the volume, path too
//! long). The progress sink here refuses such a delete before it happens,
//! mirroring the guard in `delete_engine::recycle` without its batch and
//! progress bookkeeping. Must run on a COM-initialized (STA) thread.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::core::{implement, Ref, Result, HRESULT, PCWSTR};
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
    let refused = Arc::new(AtomicBool::new(false));
    let failure = Arc::new(std::sync::Mutex::new(None::<HRESULT>));
    let outcome = unsafe { perform(path, hwnd, &refused, &failure) };
    if refused.load(Ordering::Relaxed) {
        return Err(RecycleSingleError::NotRecyclable);
    }
    let item_failure = failure.lock().ok().and_then(|failure| *failure);
    match (outcome, item_failure) {
        (_, Some(code)) => Err(RecycleSingleError::Failed(code)),
        (Err(error), None) => Err(RecycleSingleError::Failed(error.code())),
        (Ok(true), None) => Err(RecycleSingleError::Failed(E_ABORT)),
        (Ok(false), None) => Ok(()),
    }
}

/// Runs the operation; `Ok(aborted)` reports `GetAnyOperationsAborted`.
unsafe fn perform(
    path: &Path,
    hwnd: HWND,
    refused: &Arc<AtomicBool>,
    failure: &Arc<std::sync::Mutex<Option<HRESULT>>>,
) -> Result<bool> {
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
    let sink: IFileOperationProgressSink = Sink {
        refused: refused.clone(),
        failure: failure.clone(),
    }
    .into();
    shell.DeleteItem(&item, &sink)?;
    shell.PerformOperations()?;
    Ok(shell.GetAnyOperationsAborted()?.as_bool())
}

#[implement(IFileOperationProgressSink)]
struct Sink {
    refused: Arc<AtomicBool>,
    failure: Arc<std::sync::Mutex<Option<HRESULT>>>,
}

#[allow(non_snake_case, unused_variables)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, hrresult: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, dwflags: u32, psiitem: Ref<IShellItem>) -> Result<()> {
        // Shell sets the recycle flag per item; without it the delete would
        // be permanent.
        if dwflags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.refused.store(true, Ordering::Relaxed);
            return Err(E_ABORT.into());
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
        if hrdelete.is_err() {
            if let Ok(mut failure) = self.failure.lock() {
                failure.get_or_insert(hrdelete);
            }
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
