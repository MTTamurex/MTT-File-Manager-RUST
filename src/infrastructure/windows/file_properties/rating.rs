//! The star rating Explorer shows: `System.Rating` holds 0–99, displayed as
//! 0–5 stars. The bands and the values written for each star are Windows'
//! own (`RATING_*_STAR_MIN/SET/MAX` in propkey.h).
use crate::domain::list_columns::PropertyId;

/// System.Rating
pub const RATING: PropertyId = PropertyId {
    fmtid: 0x64440492_4c8b_11d1_8b70_080036b11a03,
    pid: 9,
};

/// Lowest stored value of each star count, from one star to five.
const BAND_STARTS: [u32; 5] = [1, 13, 38, 63, 88];
/// Value Windows stores for each star count, from one star to five.
const STORED: [u32; 5] = [1, 25, 50, 75, 99];

/// Stars for a stored rating; 0 when unrated.
pub fn stars(rating: u32) -> u8 {
    BAND_STARTS
        .iter()
        .take_while(|&&start| rating >= start)
        .count() as u8
}

/// The value to store for `stars` (1–5); `None` clears the rating.
pub fn stored(stars: u8) -> Option<u32> {
    STORED.get(usize::from(stars).checked_sub(1)?).copied()
}

#[cfg(test)]
mod tests {
    use super::{stars, stored};

    #[test]
    fn stored_values_fall_in_windows_bands() {
        assert_eq!(stars(0), 0);
        assert_eq!(
            [1, 12, 13, 37, 38, 62, 63, 87, 88, 99].map(stars),
            [1, 1, 2, 2, 3, 3, 4, 4, 5, 5]
        );
    }

    #[test]
    fn each_star_count_is_stored_as_windows_does_and_reads_back() {
        assert_eq!(stored(0), None);
        assert_eq!(
            (1..=5).map(stored).collect::<Vec<_>>(),
            [1, 25, 50, 75, 99].map(Some)
        );
        assert_eq!(stored(6), None);
        for count in 1..=5 {
            assert_eq!(stars(stored(count).unwrap()), count);
        }
    }
}
