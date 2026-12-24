//! Records where each requested item of a Shell move, copy or recycle ended
//! up, including a name the user chose in a conflict ("keep both") and the
//! Recycle Bin entry of a deleted item, so the operation can be undone.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows::core::{implement, Ref, Result, HRESULT, PCWSTR};
use windows::Win32::Foundation::S_FALSE;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::*;

/// What a Shell move, copy or delete reports back: whether it finished
/// without errors or cancellation, and every requested item it moved, copied
/// or recycled as `(source, final path)` (for a recycled item, its Recycle Bin
/// entry). An item deleted for good has no final path and is not listed.
/// `tracked` is false when the operation ran without reporting its items, so
/// `transferred` is empty whatever it did.
#[derive(Debug, Default)]
pub struct ShellTransferOutcome {
    pub succeeded: bool,
    pub transferred: Vec<(PathBuf, PathBuf)>,
    pub tracked: bool,
}

impl ShellTransferOutcome {
    pub(super) fn untracked(succeeded: bool) -> Self {
        Self {
            succeeded,
            ..Self::default()
        }
    }
}

/// Compares paths the way Windows resolves them: without case, a `\\?\`
/// prefix or a trailing separator.
pub(crate) fn comparable_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = path
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| path.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or_else(|| path.into_owned());
    path.trim_end_matches(['\\', '/']).to_lowercase()
}

/// Whether Shell finished an item. Several success codes are not completions:
/// a skipped, pending or retried item also reports one.
pub(super) fn completed(result: HRESULT) -> bool {
    result.is_ok()
        && ![
            S_FALSE,
            COPYENGINE_S_PENDING,
            COPYENGINE_S_PENDING_DELETE,
            COPYENGINE_S_USER_IGNORED,
            COPYENGINE_S_USER_RETRY,
            COPYENGINE_S_NOT_HANDLED,
            COPYENGINE_S_PROGRESS_PAUSE,
            COPYENGINE_S_CLOSE_PROGRAM,
        ]
        .contains(&result)
}

/// Runs a prepared move, copy or delete and records where each requested
/// item ended up.
pub(super) unsafe fn perform_tracked(
    file_op: &IFileOperation,
    paths: &[PathBuf],
) -> ShellTransferOutcome {
    let tracked = Arc::new(Mutex::new(Vec::new()));
    let sink: IFileOperationProgressSink = TransferSink::new(paths, tracked.clone()).into();
    let cookie = file_op.Advise(&sink).ok();
    let succeeded = file_op.PerformOperations().is_ok()
        && file_op
            .GetAnyOperationsAborted()
            .map(|aborted| !aborted.as_bool())
            .unwrap_or(false);
    if let Some(cookie) = cookie {
        let _ = file_op.Unadvise(cookie);
    }
    let transferred = std::mem::take(&mut *tracked.lock().unwrap_or_else(|e| e.into_inner()));
    ShellTransferOutcome {
        succeeded,
        transferred,
        tracked: true,
    }
}

/// Shell also reports the children of a folder it copies, deletes or moves
/// across volumes; only the requested items are kept.
#[implement(IFileOperationProgressSink)]
struct TransferSink {
    /// Looked up for every reported file, so a map keeps large operations linear.
    requested: HashMap<String, PathBuf>,
    tracked: Arc<Mutex<Vec<(PathBuf, PathBuf)>>>,
}

impl TransferSink {
    fn new(requested: &[PathBuf], tracked: Arc<Mutex<Vec<(PathBuf, PathBuf)>>>) -> Self {
        Self {
            requested: requested
                .iter()
                .map(|path| (comparable_path(path), path.clone()))
                .collect(),
            tracked,
        }
    }

    fn requested(&self, item: Ref<IShellItem>) -> Option<PathBuf> {
        let source = item_path(item)?;
        self.requested.get(&comparable_path(&source)).cloned()
    }

    fn record(&self, item: Ref<IShellItem>, result: HRESULT, created: Ref<IShellItem>) {
        if !completed(result) {
            return;
        }
        let (Some(requested), Some(destination)) = (self.requested(item), item_path(created))
        else {
            return;
        };
        self.tracked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((requested, destination));
    }
}

/// The file system path of an item. A Recycle Bin entry has none of its own
/// kind, but its parsing name is the physical `$R…` path.
pub(super) fn item_path(item: Ref<IShellItem>) -> Option<PathBuf> {
    let item = item.as_ref()?;
    [SIGDN_FILESYSPATH, SIGDN_DESKTOPABSOLUTEPARSING]
        .into_iter()
        .find_map(|kind| unsafe {
            let name = item.GetDisplayName(kind).ok()?;
            let path = name.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(name.0.cast()));
            path.filter(|path| path.is_absolute())
        })
}

#[allow(non_snake_case, unused_variables)]
impl IFileOperationProgressSink_Impl for TransferSink_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, hrresult: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Ok(())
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
        Ok(())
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
        self.record(psiitem, hrmove, psinewlycreated);
        Ok(())
    }
    fn PreCopyItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Ok(())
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
        self.record(psiitem, hrcopy, psinewlycreated);
        Ok(())
    }
    fn PreDeleteItem(&self, dwflags: u32, psiitem: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        dwflags: u32,
        psiitem: Ref<IShellItem>,
        hrdelete: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> Result<()> {
        // A recycled item's new item is its bin entry; one deleted for good has none.
        self.record(psiitem, hrdelete, psinewlycreated);
        Ok(())
    }
    fn PreNewItem(
        &self,
        dwflags: u32,
        psidestinationfolder: Ref<IShellItem>,
        psznewname: &PCWSTR,
    ) -> Result<()> {
        Ok(())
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparable_paths_ignore_case_prefix_and_trailing_separator() {
        assert_eq!(
            comparable_path(Path::new(r"\\?\C:\Folder\File.txt")),
            comparable_path(Path::new(r"c:\folder\file.txt"))
        );
        assert_eq!(
            comparable_path(Path::new(r"\\?\UNC\server\share\Folder\")),
            comparable_path(Path::new(r"\\server\share\folder"))
        );
    }
}
