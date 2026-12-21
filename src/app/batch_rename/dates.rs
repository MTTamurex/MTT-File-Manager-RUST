//! Rewrites dates found in a filename as `YYYY-MM-DD`.

use rust_i18n::t;

/// How to read a date whose year comes last, such as `03-04-2024`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayMonthOrder {
    DayFirst,
    MonthFirst,
}

impl DayMonthOrder {
    pub fn display_name(&self) -> String {
        match self {
            DayMonthOrder::DayFirst => t!("batch_rename.date_day_first").to_string(),
            DayMonthOrder::MonthFirst => t!("batch_rename.date_month_first").to_string(),
        }
    }
}

const SEPARATORS: &[u8] = b"-_.";
const YEARS: std::ops::RangeInclusive<u32> = 1900..=2099;

/// Replaces every recognised calendar date in `text` with `YYYY-MM-DD`.
///
/// Recognised forms: `YYYY-MM-DD` and `YYYYMMDD`, and day, month and year in
/// the order given by `order`. Separated forms may use `-`, `_` or `.` (the
/// same one twice) and one- or two-digit days and months. A date must not
/// touch other digits and must exist in the calendar.
pub(crate) fn standardize_dates(text: &str, order: DayMonthOrder) -> String {
    let bytes = text.as_bytes();
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    let mut position = 0;
    while position < bytes.len() {
        if !bytes[position].is_ascii_digit() {
            position += 1;
            continue;
        }
        match date_at(bytes, position, order) {
            Some((date, end)) => {
                output.push_str(&text[copied..position]);
                output.push_str(&date);
                copied = end;
                position = end;
            }
            None => position = digits_end(bytes, position),
        }
    }
    output.push_str(&text[copied..]);
    output
}

/// The date starting at `start`, the first digit of a run, and where it ends.
fn date_at(bytes: &[u8], start: usize, order: DayMonthOrder) -> Option<(String, usize)> {
    let first = digits_end(bytes, start);
    let first_len = first - start;
    if first_len == 8 {
        let digits = &bytes[start..first];
        return format_date(
            number(&digits[..4]),
            number(&digits[4..6]),
            number(&digits[6..]),
        )
        .map(|date| (date, first));
    }
    let separator = *bytes.get(first)?;
    if !SEPARATORS.contains(&separator) {
        return None;
    }
    let second_start = first + 1;
    let second = digits_end(bytes, second_start);
    if bytes.get(second) != Some(&separator) {
        return None;
    }
    let third_start = second + 1;
    let third = digits_end(bytes, third_start);
    let parts = [
        &bytes[start..first],
        &bytes[second_start..second],
        &bytes[third_start..third],
    ];
    let (year, month, day) = match parts.map(<[u8]>::len) {
        [4, 1..=2, 1..=2] => (parts[0], parts[1], parts[2]),
        [1..=2, 1..=2, 4] => {
            // A numeric prefix must not consume the year of an existing ISO
            // date. The four-digit run can only start a year-first date, so
            // this lookahead never recurses again.
            if bytes.get(third) == Some(&b'-')
                && date_at(bytes, third_start, order)
                    .is_some_and(|(_, end)| end - third_start == 10)
            {
                return None;
            }
            match order {
                DayMonthOrder::DayFirst => (parts[2], parts[1], parts[0]),
                DayMonthOrder::MonthFirst => (parts[2], parts[0], parts[1]),
            }
        }
        _ => return None,
    };
    format_date(number(year), number(month), number(day)).map(|date| (date, third))
}

fn digits_end(bytes: &[u8], start: usize) -> usize {
    start
        + bytes[start..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
}

/// Parses at most eight ASCII digits.
fn number(digits: &[u8]) -> u32 {
    digits
        .iter()
        .fold(0, |value, digit| value * 10 + u32::from(digit - b'0'))
}

fn format_date(year: u32, month: u32, day: u32) -> Option<String> {
    let valid = YEARS.contains(&year)
        && (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day);
    valid.then(|| format!("{year:04}-{month:02}-{day:02}"))
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::DayMonthOrder::{DayFirst, MonthFirst};
    use super::*;

    #[test]
    fn year_first_forms_are_normalised() {
        for name in [
            "IMG_20240403",
            "IMG_2024-04-03",
            "IMG_2024_4_3",
            "IMG_2024.04.03",
        ] {
            assert_eq!(standardize_dates(name, DayFirst), "IMG_2024-04-03");
        }
    }

    #[test]
    fn year_last_forms_follow_the_chosen_order() {
        assert_eq!(
            standardize_dates("report 03-04-2024", DayFirst),
            "report 2024-04-03"
        );
        assert_eq!(
            standardize_dates("report 03-04-2024", MonthFirst),
            "report 2024-03-04"
        );
        assert_eq!(
            standardize_dates("report 3.4.2024", DayFirst),
            "report 2024-04-03"
        );
    }

    #[test]
    fn every_date_in_the_name_is_rewritten() {
        assert_eq!(
            standardize_dates("from 01.02.2023 to 20230315", DayFirst),
            "from 2023-02-01 to 2023-03-15"
        );
    }

    #[test]
    fn a_numeric_prefix_cannot_change_a_standardized_date() {
        for order in [DayFirst, MonthFirst] {
            for prefix in ["01-02-", "1_2_", "01.02."] {
                let original = format!("{prefix}20240930 to 20240229");
                let once = standardize_dates(&original, order);
                assert_eq!(once, format!("{prefix}2024-09-30 to 2024-02-29"));
                assert_eq!(standardize_dates(&once, order), once);
            }
        }
    }

    #[test]
    fn only_a_complete_valid_iso_date_takes_precedence() {
        assert_eq!(
            standardize_dates("01-02-2023-02-29", DayFirst),
            "2023-02-01-02-29"
        );
        assert_eq!(
            standardize_dates("01-02-2024-09-300", DayFirst),
            "2024-02-01-09-300"
        );
    }

    #[test]
    fn impossible_or_ambiguous_digits_are_left_alone() {
        for name in [
            "2023-02-30", // not a calendar day
            "13-13-2024", // no thirteenth month
            "1850-01-01", // outside the supported years
            "123456789",  // more than eight digits
            "2024-04_03", // mixed separators
            "x120240403", // the run is nine digits long
            "v1.2.3",     // a version number has no year
        ] {
            assert_eq!(standardize_dates(name, DayFirst), name, "{name}");
        }
    }

    #[test]
    fn leap_days_need_a_leap_year() {
        assert_eq!(standardize_dates("20240229", DayFirst), "2024-02-29");
        assert_eq!(standardize_dates("19000229", DayFirst), "19000229");
        assert_eq!(standardize_dates("20000229", DayFirst), "2000-02-29");
    }

    #[test]
    fn text_around_the_date_is_kept() {
        assert_eq!(
            standardize_dates("Ürlaub 2024.7.9 – Teil 2", DayFirst),
            "Ürlaub 2024-07-09 – Teil 2"
        );
    }
}
