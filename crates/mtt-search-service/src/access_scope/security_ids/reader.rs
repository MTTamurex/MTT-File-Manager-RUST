//! Raw reads always use the device identified during discovery. If it has
//! disappeared or its journal was replaced, leave decisions to live opens.
use std::cell::OnceCell;

use crate::access_scope::{Device, IndexedVolume};
use crate::mft_reader;

/// A directory USN read can return a zero SecurityId. On cache misses only,
/// confirm that id in the MFT on both sides of the descriptor read. Reuse
/// the device during the pass, then release it before client impersonation.
pub(crate) fn verifier(volume: &IndexedVolume) -> impl Fn(u64) -> Option<u32> + '_ {
    let reader = OnceCell::new();
    move |frn| {
        let (device, size) = reader
            .get_or_init(|| {
                let device = Device::open(volume).ok()?;
                let size = mft_reader::query_mft_geometry_pub(device.handle()).ok()?;
                Some((device, size))
            })
            .as_ref()?;
        mft_reader::read_dir_security_id(device.handle(), frn, *size)
    }
}

pub(super) fn read_ids(volume: &IndexedVolume, frns: &[u64]) -> Result<Vec<(u64, u32)>, String> {
    let device = Device::open(volume)?;
    let size = mft_reader::query_mft_geometry_pub(device.handle())?;
    Ok(frns
        .iter()
        .filter_map(|&frn| {
            mft_reader::read_dir_security_id(device.handle(), frn, size).map(|id| (frn, id))
        })
        .collect())
}
