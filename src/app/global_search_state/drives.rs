//! Drive scope of a global search. Zero means unrestricted, including drives
//! that come online after the search was saved.
use mtt_search_protocol::{drive_bit, drive_letters};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Option<String>", into = "Option<String>")]
pub struct DriveFilter(u32);

impl DriveFilter {
    pub(crate) fn is_all(self) -> bool {
        self.0 == 0
    }

    pub(crate) fn contains(self, drive: char) -> bool {
        drive_bit(drive).is_some_and(|bit| self.0 & bit != 0)
    }

    pub(crate) fn set(&mut self, drive: char, selected: bool) {
        if let Some(bit) = drive_bit(drive) {
            if selected {
                self.0 |= bit;
            } else {
                self.0 &= !bit;
            }
        }
    }

    pub(crate) fn letters(self) -> Vec<char> {
        drive_letters(self.0)
    }

    /// Keep offline selections visible and removable without widening a saved search.
    pub(crate) fn choices(self, available: u32) -> Vec<char> {
        drive_letters(available | self.0)
    }
}

// Preserve the original JSON values null and "D" for all and one drive.
impl From<DriveFilter> for Option<String> {
    fn from(value: DriveFilter) -> Self {
        (!value.is_all()).then(|| value.letters().into_iter().collect())
    }
}

impl TryFrom<Option<String>> for DriveFilter {
    type Error = &'static str;

    fn try_from(value: Option<String>) -> Result<Self, Self::Error> {
        let mut filter = Self::default();
        if let Some(letters) = value {
            if !(1..=26).contains(&letters.len()) {
                return Err("Invalid drive selection");
            }
            for drive in letters.chars() {
                if !drive.is_ascii_uppercase() || filter.contains(drive) {
                    return Err("Invalid drive letter");
                }
                filter.set(drive, true);
            }
        }
        Ok(filter)
    }
}

#[cfg(test)]
impl From<char> for DriveFilter {
    fn from(drive: char) -> Self {
        let mut filter = Self::default();
        filter.set(drive, true);
        filter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_scope_is_canonical_and_never_silently_widens() {
        let parse = serde_json::from_str::<DriveFilter>;
        assert!(parse("null").unwrap().is_all());
        let mut filter = parse(r#""D""#).unwrap();
        assert_eq!(filter.choices(0), ['D']);
        filter.set('C', true);
        assert_eq!(serde_json::to_string(&filter).unwrap(), r#""CD""#);
        assert_eq!(parse(r#""DC""#).unwrap(), filter);
        for invalid in [r#""""#, r#""d""#, r#""D1""#, r#""CC""#] {
            assert!(parse(invalid).is_err());
        }
    }
}
