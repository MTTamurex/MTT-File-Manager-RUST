use serde::{Deserialize, Serialize};

/// Error text for a request that needs the index of a drive whose indexing
/// the user turned off. Clients show it as "unavailable" and do not retry.
pub const DRIVE_INDEXING_DISABLED: &str = "Drive indexing disabled";

/// Mask with one bit per drive letter, `A` (bit 0) to `Z`.
pub const ALL_DRIVES_MASK: u32 = (1 << 26) - 1;

/// Which drives the search service indexes: a default, which also applies to
/// drives attached later, and the drives that differ from it.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexingDriveSelection {
    /// Whether a drive without an exception is indexed.
    pub index_by_default: bool,
    /// Drives that differ from the default, one bit per letter.
    pub exceptions: u32,
}

impl Default for IndexingDriveSelection {
    fn default() -> Self {
        Self::all(true)
    }
}

impl IndexingDriveSelection {
    /// Every drive, present or attached later, indexed or not.
    pub fn all(enabled: bool) -> Self {
        Self {
            index_by_default: enabled,
            exceptions: 0,
        }
    }

    /// Mask of the drives whose indexing is off.
    pub fn disabled_mask(&self) -> u32 {
        if self.index_by_default {
            self.exceptions
        } else {
            !self.exceptions & ALL_DRIVES_MASK
        }
    }

    pub fn is_disabled(&self, letter: char) -> bool {
        drive_bit(letter).is_some_and(|bit| self.disabled_mask() & bit != 0)
    }

    /// Whether every drive, new ones included, is indexed.
    pub fn all_enabled(&self) -> bool {
        self.index_by_default && self.exceptions == 0
    }

    /// The same selection with indexing of `letter` turned on or off.
    pub fn with_drive(self, letter: char, enabled: bool) -> Self {
        let Some(bit) = drive_bit(letter) else {
            return self;
        };
        let exceptions = if enabled == self.index_by_default {
            self.exceptions & !bit
        } else {
            self.exceptions | bit
        };
        Self { exceptions, ..self }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.exceptions & !ALL_DRIVES_MASK != 0 {
            return Err("drive mask has bits beyond Z".to_string());
        }
        Ok(())
    }
}

/// The selection plus what the service made of it.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexingDrivesState {
    pub selection: IndexingDriveSelection,
    /// Drives the last volume discovery found and indexes, one bit per
    /// letter. `None` until the first discovery has run. `Some(0)` means
    /// there is nothing to index, so an empty volume list is final.
    pub to_index: Option<u32>,
}

impl IndexingDrivesState {
    pub(crate) fn validate(&self) -> Result<(), String> {
        self.selection.validate()?;
        if self
            .to_index
            .is_some_and(|mask| mask & !ALL_DRIVES_MASK != 0)
        {
            return Err("drive mask has bits beyond Z".to_string());
        }
        Ok(())
    }
}

/// Bit of `letter` in a drive mask (bit 0 is `A`), or `None` for a character
/// that is not an ASCII letter.
pub fn drive_bit(letter: char) -> Option<u32> {
    letter
        .is_ascii_alphabetic()
        .then(|| 1u32 << (letter.to_ascii_uppercase() as u8 - b'A'))
}

/// Mask of the given drive letters, ignoring characters that are not letters.
pub fn drive_mask(letters: &[char]) -> u32 {
    letters
        .iter()
        .filter_map(|&letter| drive_bit(letter))
        .fold(0, |mask, bit| mask | bit)
}

/// Uppercase drive letters set in `mask`, in alphabetical order.
pub fn drive_letters(mask: u32) -> Vec<char> {
    (b'A'..=b'Z')
        .filter(|letter| mask & (1 << (letter - b'A')) != 0)
        .map(char::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_round_trips_letters_in_uppercase_order() {
        let mask = drive_mask(&['z', 'C', 'c', '1']);
        assert_eq!(mask, drive_bit('C').unwrap() | drive_bit('Z').unwrap());
        assert_eq!(drive_letters(mask), vec!['C', 'Z']);
        assert_eq!(drive_bit('?'), None);
    }

    #[test]
    fn default_applies_to_drives_without_an_exception() {
        let all_on = IndexingDriveSelection::all(true);
        assert!(all_on.all_enabled());
        assert!(!all_on.is_disabled('N'));

        let one_off = all_on.with_drive('D', false);
        assert!(one_off.is_disabled('D'));
        assert!(!one_off.is_disabled('N'));
        assert!(!one_off.all_enabled());
        assert_eq!(one_off.with_drive('D', true), all_on);

        let all_off = IndexingDriveSelection::all(false);
        assert!(all_off.is_disabled('N'));
        let one_on = all_off.with_drive('C', true);
        assert!(!one_on.is_disabled('C'));
        assert!(one_on.is_disabled('N'));
        assert_eq!(
            one_on.disabled_mask(),
            ALL_DRIVES_MASK & !drive_bit('C').unwrap()
        );
    }

    #[test]
    fn validation_rejects_bits_beyond_z() {
        assert!(IndexingDriveSelection::all(false).validate().is_ok());
        let bad = IndexingDriveSelection {
            index_by_default: true,
            exceptions: 1 << 26,
        };
        assert!(bad.validate().is_err());
    }
}
