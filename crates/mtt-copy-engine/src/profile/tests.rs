use super::*;

fn ssd(disk: u32) -> Device {
    Device {
        disk: Some(disk),
        kind: Kind::Ssd,
    }
}

fn nvme(disk: u32) -> Device {
    Device {
        disk: Some(disk),
        kind: Kind::Nvme,
    }
}

#[test]
fn same_physical_disk_is_one_shared_resource() {
    let policy = choose(&[nvme(1)], nvme(1), Some(0));
    assert!(policy.info.shared_device);
    assert_eq!(policy.resources, vec![Resource::Disk(1)]);
}

#[test]
fn nvme_runs_wide_even_on_the_windows_disk() {
    let policy = choose(&[nvme(0)], nvme(0), Some(0));
    assert!(policy.info.system_device && policy.info.shared_device);
    assert_eq!((policy.info.workers, policy.info.large_workers), (16, 2));
}

#[test]
fn the_slowest_endpoint_sets_the_limits() {
    let policy = choose(&[nvme(0)], ssd(2), Some(0));
    assert_eq!((policy.info.workers, policy.info.large_workers), (8, 1));
    let usb = Device {
        disk: Some(3),
        kind: Kind::Removable,
    };
    let policy = choose(&[nvme(0)], usb, Some(0));
    assert_eq!((policy.info.workers, policy.info.large_workers), (4, 1));
    assert!(!policy.info.conservative);
}

#[test]
fn hdd_remote_unknown_or_missing_system_identity_uses_one_worker() {
    for device in [
        Device {
            disk: Some(1),
            kind: Kind::Hdd,
        },
        Device {
            disk: None,
            kind: Kind::Unknown,
        },
        Device {
            disk: None,
            kind: Kind::Remote,
        },
    ] {
        let policy = choose(&[device], ssd(2), Some(0));
        assert_eq!(policy.info.workers, 1);
        assert_eq!(policy.info.large_workers, 1);
    }
    assert_eq!(choose(&[ssd(1)], ssd(2), None).info.workers, 1);
    assert!(
        choose(&[ssd(1), ssd(2)], ssd(2), Some(0))
            .info
            .shared_device
    );
}

#[cfg(windows)]
#[test]
fn real_volume_probe_is_one_shared_disk_within_the_measured_limits() {
    let directory = tempfile::tempdir().unwrap();
    let policy = profile(&[directory.path().to_path_buf()], directory.path());
    assert_eq!(policy.resources.len(), 1);
    assert!(policy.info.workers <= limits(Kind::Nvme).0);
    assert!(policy.info.large_workers <= limits(Kind::Nvme).1);
}

#[test]
fn bus_type_refines_solid_state_and_removable_media() {
    assert_eq!(classify(Some(false), Some(BUS_NVME)), Kind::Nvme);
    assert_eq!(classify(Some(false), Some(11)), Kind::Ssd);
    assert_eq!(classify(Some(false), None), Kind::Ssd);
    assert_eq!(classify(Some(true), Some(BUS_NVME)), Kind::Hdd);
    assert_eq!(classify(Some(true), Some(BUS_USB)), Kind::Hdd);
    assert_eq!(classify(Some(false), Some(BUS_USB)), Kind::Removable);
    assert_eq!(classify(None, Some(BUS_SD)), Kind::Removable);
    assert_eq!(classify(None, Some(BUS_USB)), Kind::Unknown);
    assert_eq!(classify(None, Some(BUS_NVME)), Kind::Unknown);
}
