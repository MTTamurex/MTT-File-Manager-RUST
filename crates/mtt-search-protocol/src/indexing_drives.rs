/// Error text for a request that needs the index of a drive whose indexing
/// the user turned off. Clients show it as "unavailable" and do not retry.
pub const DRIVE_INDEXING_DISABLED: &str = "Drive indexing disabled";

/// Number of drive letters (`A` to `Z`).
pub const DRIVE_LETTER_COUNT: usize = 26;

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

pub(crate) fn validate_drive_letters(letters: &[char]) -> Result<(), String> {
    if letters.len() > DRIVE_LETTER_COUNT {
        return Err(format!(
            "too many drive letters ({}, max {})",
            letters.len(),
            DRIVE_LETTER_COUNT
        ));
    }
    if letters.iter().any(|letter| !letter.is_ascii_alphabetic()) {
        return Err("drive letter must be an ASCII letter".to_string());
    }
    Ok(())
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
    fn validation_rejects_non_letters_and_oversized_lists() {
        assert!(validate_drive_letters(&['C', 'd']).is_ok());
        assert!(validate_drive_letters(&['1']).is_err());
        assert!(validate_drive_letters(&['A'; DRIVE_LETTER_COUNT + 1]).is_err());
    }
}
