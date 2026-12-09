//! The rows of Explorer's permission grid, and which of them an access mask
//! fills in.
use windows::Win32::Security::{MapGenericMask, GENERIC_MAPPING};
use windows::Win32::Storage::FileSystem::{
    FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
};

/// A row of the grid, in Explorer's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    FullControl,
    Modify,
    ReadAndExecute,
    /// Folders only: the same rights as Read & execute.
    ListFolderContents,
    Read,
    Write,
    /// Rights the mask holds beyond every row it fills.
    Special,
}

impl Permission {
    pub const ROWS: [Self; 7] = [
        Self::FullControl,
        Self::Modify,
        Self::ReadAndExecute,
        Self::ListFolderContents,
        Self::Read,
        Self::Write,
        Self::Special,
    ];

    /// The access rights the row stands for; `None` for the computed rows.
    fn rights(self) -> Option<u32> {
        // Masks Explorer writes for each row of its dialog.
        Some(match self {
            Self::FullControl => 0x001F_01FF,
            Self::Modify => 0x0013_01BF,
            Self::ReadAndExecute => 0x0012_00A9,
            Self::Read => 0x0012_0089,
            Self::Write => 0x0010_0116,
            Self::ListFolderContents | Self::Special => return None,
        })
    }
}

/// The rows one access mask fills, as a set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rights(u8);

impl Rights {
    pub fn has(self, permission: Permission) -> bool {
        self.0 & Self::bit(permission) != 0
    }

    fn bit(permission: Permission) -> u8 {
        1 << permission as u8
    }

    fn add(&mut self, permission: Permission) {
        self.0 |= Self::bit(permission);
    }

    /// Generic rights are first turned into file rights by Windows' own file
    /// mapping, then each row is filled when all its rights are present.
    pub fn of(mask: u32, is_dir: bool) -> Self {
        let mapping = GENERIC_MAPPING {
            GenericRead: FILE_GENERIC_READ.0,
            GenericWrite: FILE_GENERIC_WRITE.0,
            GenericExecute: FILE_GENERIC_EXECUTE.0,
            GenericAll: FILE_ALL_ACCESS.0,
        };
        let mut mask = mask;
        // SAFETY: both pointers are to live locals.
        unsafe { MapGenericMask(&mut mask, &mapping) };
        let mut rights = Self::default();
        let mut explained = 0u32;
        for permission in Permission::ROWS {
            let Some(needed) = permission.rights() else {
                continue;
            };
            if mask & needed == needed {
                rights.add(permission);
                explained |= needed;
            }
        }
        if is_dir && rights.has(Permission::ReadAndExecute) {
            rights.add(Permission::ListFolderContents);
        }
        if mask & !explained != 0 {
            rights.add(Permission::Special);
        }
        rights
    }
}

#[cfg(test)]
mod tests {
    use super::{Permission, Rights};
    use Permission::*;

    fn rows(rights: Rights) -> Vec<Permission> {
        Permission::ROWS
            .into_iter()
            .filter(|row| rights.has(*row))
            .collect()
    }

    #[test]
    fn explorers_own_masks_fill_their_rows_and_those_they_include() {
        assert_eq!(
            rows(Rights::of(0x001F_01FF, false)),
            [FullControl, Modify, ReadAndExecute, Read, Write]
        );
        assert_eq!(
            rows(Rights::of(0x0013_01BF, true)),
            [Modify, ReadAndExecute, ListFolderContents, Read, Write]
        );
        assert_eq!(rows(Rights::of(0x0012_0089, false)), [Read]);
        assert!(rows(Rights::of(0, true)).is_empty());
    }

    #[test]
    fn generic_rights_are_mapped_like_file_rights() {
        assert_eq!(
            Rights::of(0x1000_0000, false),
            Rights::of(0x001F_01FF, false)
        );
        assert_eq!(rows(Rights::of(0x8000_0000, false)), [Read]);
        assert_eq!(rows(Rights::of(0xA000_0000, false)), [ReadAndExecute, Read]);
    }

    #[test]
    fn a_right_no_filled_row_includes_shows_as_special() {
        // Change permissions (WRITE_DAC) on its own.
        assert_eq!(rows(Rights::of(0x0004_0000, false)), [Special]);
        // Read plus delete.
        assert_eq!(rows(Rights::of(0x0013_0089, false)), [Read, Special]);
        // Full control explains everything.
        assert!(!Rights::of(0x001F_01FF, true).has(Special));
    }
}
