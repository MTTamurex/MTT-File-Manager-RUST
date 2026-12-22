//! Tells the shelf how a copy or move it started ended, so it keeps only the
//! items that still need to be transferred.

use super::{FileOperationRequest, FileOperationResult};
use crate::app::shelf_state::ShelfSettlement;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

pub(super) struct ShelfReport {
    token: u64,
    paths: Vec<PathBuf>,
    moving: bool,
}

impl ShelfReport {
    pub(super) fn for_request(request: &FileOperationRequest) -> Option<Self> {
        let (token, paths, moving) = match request {
            FileOperationRequest::CopyBatch {
                shelf_token, paths, ..
            } => (shelf_token, paths, false),
            FileOperationRequest::MoveBatch {
                shelf_token, paths, ..
            } => (shelf_token, paths, true),
            _ => return None,
        };
        Some(Self {
            token: (*token)?,
            paths: paths.clone(),
            moving,
        })
    }

    /// `finished_here` is false when the transfer was handed to another
    /// program or worker, or the handler panicked: its result is unknown.
    /// `copy_clean` is the copy handler's verdict, `None` when it gave none.
    pub(super) fn send(
        self,
        finished_here: bool,
        copy_clean: Option<bool>,
        sender: &Sender<FileOperationResult>,
    ) {
        let settlement = settlement(self.moving, finished_here, copy_clean, || {
            self.paths
                .iter()
                .filter(|path| std::fs::symlink_metadata(path).is_ok())
                .cloned()
                .collect()
        });
        let _ = sender.send(FileOperationResult::ShelfTransferSettled {
            token: self.token,
            settlement,
        });
    }
}

fn settlement(
    moving: bool,
    finished_here: bool,
    copy_clean: Option<bool>,
    remaining: impl FnOnce() -> Vec<PathBuf>,
) -> ShelfSettlement {
    if !finished_here {
        return ShelfSettlement::Unknown;
    }
    let remaining = remaining();
    let clean = if moving {
        remaining.is_empty()
    } else {
        copy_clean.unwrap_or(false)
    };
    ShelfSettlement::Known { clean, remaining }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handed_off_transfer_is_unknown() {
        let settlement = settlement(true, false, None, || unreachable!("no disk check"));
        assert_eq!(settlement, ShelfSettlement::Unknown);
    }

    #[test]
    fn a_move_is_clean_when_no_source_is_left() {
        let left = vec![PathBuf::from("left.txt")];
        assert_eq!(
            settlement(true, true, None, || left.clone()),
            ShelfSettlement::Known {
                clean: false,
                remaining: left,
            }
        );
        assert_eq!(
            settlement(true, true, None, Vec::new),
            ShelfSettlement::Known {
                clean: true,
                remaining: Vec::new(),
            }
        );
    }

    #[test]
    fn a_copy_is_clean_only_on_the_handler_verdict() {
        for (verdict, clean) in [(Some(true), true), (Some(false), false), (None, false)] {
            let ShelfSettlement::Known { clean: actual, .. } =
                settlement(false, true, verdict, Vec::new)
            else {
                panic!("a finished copy has a known result");
            };
            assert_eq!(actual, clean);
        }
    }

    #[test]
    fn only_shelf_requests_report() {
        let hwnd = windows::Win32::Foundation::HWND::default();
        let plain = FileOperationRequest::copy_batch(vec!["a.txt".into()], "dest".into(), hwnd);
        assert!(ShelfReport::for_request(&plain).is_none());
        let shelf = FileOperationRequest::move_batch(vec!["a.txt".into()], "dest".into(), hwnd)
            .with_shelf_token(4);
        let report = ShelfReport::for_request(&shelf).unwrap();
        assert_eq!((report.token, report.moving), (4, true));
    }
}
