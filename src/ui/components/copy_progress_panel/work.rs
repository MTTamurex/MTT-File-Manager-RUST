//! Logical progress includes renames. Transfer statistics exclude both renames
//! and bytes discarded before publication.
use super::CopyOperation;
use std::sync::atomic::Ordering::Relaxed;

pub(super) struct TransferWork {
    size: u64,
    renamed: u64,
    pub copied: u64,
    pub transferred: u64,
    pub verified: u64,
    pub verify: bool,
    pub show_transfer: bool,
}

impl TransferWork {
    pub fn read(job: &CopyOperation) -> Self {
        let p = &job.progress;
        let size = p.total_bytes.load(Relaxed);
        // A copy callback publishes bytes_copied and transferred separately.
        // Their temporary difference is not evidence of a rename.
        let (transferred, renamed) = if job.moving {
            let api = p.telemetry.transferred.load(Relaxed);
            let discarded = p.telemetry.rolled_back.load(Relaxed);
            (
                api.saturating_sub(discarded),
                p.telemetry.renamed.load(Relaxed),
            )
        } else {
            (p.bytes_copied.load(Relaxed), 0)
        };
        // Some copy APIs only report their final byte count at publication,
        // after verification has already started.
        let verify_limit = if job.moving { transferred } else { size };
        Self {
            size,
            renamed,
            copied: transferred.saturating_add(renamed),
            transferred,
            verified: p.bytes_verified.load(Relaxed).min(verify_limit),
            verify: p.verify.load(Relaxed),
            show_transfer: job.deletion.is_none() && (!job.moving || transferred > 0),
        }
    }

    pub fn progress(&self) -> (u64, u64) {
        let copied = self.copied.min(self.size);
        if !self.verify {
            return (copied, self.size);
        }
        // Keep the two-pass weight from the start. A rename completes both
        // shares immediately; only transferred bytes require readback.
        let done = copied
            .saturating_add(self.renamed)
            .saturating_add(self.verified);
        let total = self.size.saturating_mul(2);
        (done.min(total), total)
    }

    pub fn verifying(&self) -> bool {
        self.verify && self.copied >= self.size && self.verified < self.transferred.min(self.size)
    }

    // During a mixed move the remaining items may still be renamed.
    pub fn transfer_total(&self) -> Option<u64> {
        if self.transferred == self.copied {
            Some(self.size)
        } else if self.copied >= self.size {
            Some(self.transferred)
        } else {
            None
        }
    }
}
