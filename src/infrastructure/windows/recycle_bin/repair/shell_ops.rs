//! Moves and permanent deletions of single data entries through Shell, which
//! handles cross-volume moves, attributes and long paths. No Shell dialog is
//! shown; an entry only an administrator may change gets the system elevation
//! prompt.
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::{Result, PCWSTR};
use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, FILEOPERATION_FLAGS,
    FOFX_EARLYFAILURE, FOFX_SHOWELEVATIONPROMPT, FOF_NOCONFIRMATION, FOF_NOCONFIRMMKDIR,
    FOF_NOERRORUI, FOF_RENAMEONCOLLISION, FOF_SILENT,
};

fn quiet() -> FILEOPERATION_FLAGS {
    FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOFX_EARLYFAILURE | FOFX_SHOWELEVATIONPROMPT
}

/// Moves `data` into `folder` as `name`; an existing name gets a new one.
pub(super) fn move_item(data: &Path, folder: &Path, name: &str) -> Result<()> {
    let source = item(data)?;
    let destination = item(folder)?;
    let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    perform(
        quiet() | FOF_RENAMEONCOLLISION | FOF_NOCONFIRMMKDIR,
        |operation| unsafe {
            // SAFETY: `name` is NUL-terminated and outlives the operation.
            operation.MoveItem(&source, &destination, PCWSTR(name.as_ptr()), None)
        },
    )
}

/// Deletes `data` permanently: the flags never include undo.
pub(super) fn delete_item(data: &Path) -> Result<()> {
    let target = item(data)?;
    // SAFETY: the item outlives the operation.
    perform(quiet(), |operation| unsafe {
        operation.DeleteItem(&target, None)
    })
}

fn item(path: &Path) -> Result<IShellItem> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is a NUL-terminated path that outlives the call.
    unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
}

fn perform(
    flags: FILEOPERATION_FLAGS,
    queue: impl FnOnce(&IFileOperation) -> Result<()>,
) -> Result<()> {
    // SAFETY: COM calls on the caller's apartment with owned interfaces.
    unsafe {
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        operation.SetOperationFlags(flags)?;
        queue(&operation)?;
        operation.PerformOperations()?;
        if operation.GetAnyOperationsAborted()?.as_bool() {
            return Err(E_ABORT.into());
        }
    }
    Ok(())
}
