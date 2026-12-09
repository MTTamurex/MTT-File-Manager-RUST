//! Per-job policy. Only Windows-reported disk identities are used, never drive letters.
#[cfg(test)]
mod tests;
pub(crate) mod windows;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub(crate) const LARGE_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Solid state on the NVMe bus.
    Nvme,
    /// Solid state on SATA, SAS, RAID or another internal bus.
    Ssd,
    Hdd,
    /// USB media without seek penalty, and SD and MMC cards.
    Removable,
    Remote,
    Unknown,
}

/// `(workers, large_workers)` by the slowest kind involved, measured with the
/// `parallel_benchmark` test (small files: 1-64 KiB; large: 256 MiB):
/// - NVMe: small files keep gaining up to 16 parallel copies, also within one
///   disk and on the Windows disk; large files peak at 2.
/// - SATA SSD: small files gain up to 8; large files gain nothing in parallel.
/// - USB flash: small files gain about 30% at 4; large files are best alone.
/// - Disks with seek penalty, network and unknown devices were not measured and
///   stay sequential.
pub(crate) fn limits(kind: Kind) -> (usize, usize) {
    match kind {
        Kind::Nvme => (16, 2),
        Kind::Ssd => (8, 1),
        Kind::Removable => (4, 1),
        Kind::Hdd | Kind::Remote | Kind::Unknown => (1, 1),
    }
}

/// Slower kinds first: the slowest endpoint sets the pace.
fn speed_rank(kind: Kind) -> u8 {
    match kind {
        Kind::Hdd | Kind::Remote | Kind::Unknown => 0,
        Kind::Removable => 1,
        Kind::Ssd => 2,
        Kind::Nvme => 3,
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Device {
    pub disk: Option<u32>,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Resource {
    Disk(u32),
    Unknown,
}

/// Privacy-safe description: no volume names, device numbers, paths or serials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolicyInfo {
    pub workers: usize,
    pub large_workers: usize,
    pub shared_device: bool,
    pub system_device: bool,
    pub conservative: bool,
}

pub(crate) struct Policy {
    pub info: PolicyInfo,
    pub resources: Vec<Resource>,
}

/// Windows STORAGE_BUS_TYPE values that matter here.
const BUS_USB: i32 = 7;
const BUS_SD: i32 = 12;
const BUS_MMC: i32 = 13;
const BUS_NVME: i32 = 17;

/// From the disk's seek penalty and bus type; either may be unknown.
pub(crate) fn classify(seek_penalty: Option<bool>, bus: Option<i32>) -> Kind {
    match (bus, seek_penalty) {
        (_, Some(true)) => Kind::Hdd,
        // Flash drives and card readers: their solid-state claim says little
        // about how they handle parallel writes. USB may also be a hard disk
        // behind a bridge that does not answer, so it must claim no seek penalty.
        (Some(BUS_SD | BUS_MMC), _) | (Some(BUS_USB), Some(false)) => Kind::Removable,
        (Some(BUS_NVME), Some(false)) => Kind::Nvme,
        (_, Some(false)) => Kind::Ssd,
        (_, None) => Kind::Unknown,
    }
}

pub(crate) fn profile(sources: &[PathBuf], destination: &Path) -> Policy {
    windows::profile(sources, destination)
}

pub(crate) fn choose(sources: &[Device], destination: Device, system_disk: Option<u32>) -> Policy {
    let devices: Vec<_> = sources.iter().copied().chain(Some(destination)).collect();
    let shared_device =
        destination.disk.is_some() && sources.iter().any(|d| d.disk == destination.disk);
    let system_device = system_disk.is_some() && devices.iter().any(|d| d.disk == system_disk);
    // Without disk identities the shared budget cannot be enforced.
    let identified = system_disk.is_some() && devices.iter().all(|d| d.disk.is_some());
    let kind = devices
        .iter()
        .map(|d| d.kind)
        .min_by_key(|kind| speed_rank(*kind))
        .filter(|_| identified)
        .unwrap_or(Kind::Unknown);
    let conservative = speed_rank(kind) == 0;
    let (workers, large_workers) = limits(kind);
    let resources: BTreeSet<_> = devices
        .iter()
        .map(|d| d.disk.map(Resource::Disk).unwrap_or(Resource::Unknown))
        .collect();
    Policy {
        info: PolicyInfo {
            workers,
            large_workers,
            shared_device,
            system_device,
            conservative,
        },
        resources: resources.into_iter().collect(),
    }
}
