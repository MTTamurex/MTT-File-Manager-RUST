//! Maps access masks to the basic permissions Explorer's Security tab shows.

const FULL_CONTROL: u32 = 0x001F_01FF;
const MODIFY: u32 = 0x0013_01BF;
const READ_EXECUTE: u32 = 0x0012_00A9;
const READ: u32 = 0x0012_0089;
const WRITE: u32 = 0x0010_0116;

const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_EXECUTE: u32 = 0x2000_0000;
const GENERIC_ALL: u32 = 0x1000_0000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rights {
    pub full_control: bool,
    pub modify: bool,
    pub read_execute: bool,
    /// Folders only; same mask as Read & execute, inherited by folders.
    pub list_folder: bool,
    pub read: bool,
    pub write: bool,
    pub special: bool,
}

impl Rights {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Generic bits expand to the file-specific rights they stand for.
pub fn expand_generic(mask: u32) -> u32 {
    let mut expanded = mask & !(GENERIC_READ | GENERIC_WRITE | GENERIC_EXECUTE | GENERIC_ALL);
    if mask & GENERIC_READ != 0 {
        expanded |= READ;
    }
    if mask & GENERIC_WRITE != 0 {
        expanded |= 0x0012_0116;
    }
    if mask & GENERIC_EXECUTE != 0 {
        expanded |= 0x0012_00A0;
    }
    if mask & GENERIC_ALL != 0 {
        expanded |= FULL_CONTROL;
    }
    expanded
}

/// A combination is "special" when bits remain outside every basic permission it grants.
pub fn from_mask(mask: u32, is_dir: bool) -> Rights {
    let mask = expand_generic(mask);
    let has = |bits: u32| mask & bits == bits;
    let mut rights = Rights {
        full_control: has(FULL_CONTROL),
        modify: has(MODIFY),
        read_execute: has(READ_EXECUTE),
        list_folder: is_dir && has(READ_EXECUTE),
        read: has(READ),
        write: has(WRITE),
        special: false,
    };
    let covered = [
        (rights.full_control, FULL_CONTROL),
        (rights.modify, MODIFY),
        (rights.read_execute, READ_EXECUTE),
        (rights.read, READ),
        (rights.write, WRITE),
    ]
    .into_iter()
    .filter(|(granted, _)| *granted)
    .fold(0u32, |all, (_, bits)| all | bits);
    rights.special = mask & !covered != 0;
    rights
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_control_implies_every_basic_permission() {
        let rights = from_mask(FULL_CONTROL, true);
        assert!(rights.full_control && rights.modify && rights.read_execute);
        assert!(rights.list_folder && rights.read && rights.write && !rights.special);
    }

    #[test]
    fn list_folder_is_for_folders_only() {
        assert!(!from_mask(READ_EXECUTE, false).list_folder);
        assert!(from_mask(READ_EXECUTE, true).list_folder);
    }

    #[test]
    fn generic_read_counts_as_read() {
        let rights = from_mask(GENERIC_READ, false);
        assert!(rights.read && !rights.write && !rights.special);
    }

    #[test]
    fn leftover_bits_are_special() {
        // Delete alone (0x10000) is no basic permission.
        assert_eq!(
            from_mask(0x0001_0000, false),
            Rights {
                special: true,
                ..Rights::default()
            }
        );
        assert!(from_mask(READ | 0x0001_0000, false).special);
    }
}
