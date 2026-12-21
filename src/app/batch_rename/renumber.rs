//! Replaces the first number already present in a filename.

/// Replaces the first run of ASCII digits in `text` with `number`, keeping at
/// least as many digits as the run had (so `007` stays three digits wide) and
/// at least `min_width`. `None` when `text` has no digits.
pub(crate) fn renumber_first(text: &str, number: u64, min_width: usize) -> Option<String> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let len = text[start..]
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len() - start);
    let width = len.max(min_width);
    let end = start + len;
    Some(format!(
        "{}{number:0>width$}{}",
        &text[..start],
        &text[end..]
    ))
}

#[cfg(test)]
mod tests {
    use super::renumber_first;

    #[test]
    fn only_the_first_number_changes() {
        assert_eq!(
            renumber_first("Episode 7 part 2", 12, 0).as_deref(),
            Some("Episode 12 part 2")
        );
    }

    #[test]
    fn existing_leading_zeros_set_the_minimum_width() {
        assert_eq!(
            renumber_first("clip_007", 8, 0).as_deref(),
            Some("clip_008")
        );
        assert_eq!(
            renumber_first("clip_007", 1234, 0).as_deref(),
            Some("clip_1234")
        );
        assert_eq!(renumber_first("clip_7", 8, 3).as_deref(), Some("clip_008"));
    }

    #[test]
    fn names_without_digits_are_not_renumbered() {
        assert_eq!(renumber_first("notes", 1, 0), None);
        assert_eq!(renumber_first("", 1, 0), None);
    }

    #[test]
    fn non_ascii_text_around_the_number_is_kept() {
        assert_eq!(
            renumber_first("Ação 03 – fim", 4, 0).as_deref(),
            Some("Ação 04 – fim")
        );
    }
}
