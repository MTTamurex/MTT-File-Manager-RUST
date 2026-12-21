//! Find and replace in filenames, as plain text or as a regular expression.

use crate::domain::organizer_conflict::{OrganizerConflictNameError, MAX_FILENAME_UTF16_UNITS};
use regex::{Captures, Regex, RegexBuilder};
use std::sync::LazyLock;

/// Upper bound for the compiled pattern, so a pasted expression cannot make
/// every preview rebuild expensive.
const PATTERN_SIZE_LIMIT: usize = 1 << 20;

#[derive(Debug, Default)]
pub struct ReplaceOptions {
    pub find: String,
    pub replacement: String,
    pub use_regex: bool,
    pub match_case: bool,
    pub include_extension: bool,
    compiled: Option<Compiled>,
}

#[derive(Debug)]
struct Compiled {
    find: String,
    use_regex: bool,
    match_case: bool,
    pattern: Result<Regex, String>,
}

impl Compiled {
    fn matches(&self, options: &ReplaceOptions) -> bool {
        self.find == options.find
            && self.use_regex == options.use_regex
            && self.match_case == options.match_case
    }
}

impl ReplaceOptions {
    /// Compiles the pattern again when its text or flags changed.
    pub(crate) fn refresh(&mut self) {
        if self.find.is_empty() || self.compiled.as_ref().is_some_and(|c| c.matches(self)) {
            return;
        }
        self.compiled = Some(Compiled {
            find: self.find.clone(),
            use_regex: self.use_regex,
            match_case: self.match_case,
            pattern: self.compile(),
        });
    }

    /// The pattern for the current options. `Ok(None)` when there is nothing
    /// to find.
    pub(crate) fn pattern(&self) -> Result<Option<Regex>, String> {
        if self.find.is_empty() {
            return Ok(None);
        }
        match self.compiled.as_ref().filter(|c| c.matches(self)) {
            Some(compiled) => compiled.pattern.clone().map(Some),
            None => self.compile().map(Some),
        }
    }

    /// The reason the regular expression cannot be used, if any.
    pub(crate) fn error(&self) -> Option<String> {
        self.pattern().err()
    }

    fn compile(&self) -> Result<Regex, String> {
        let source = if self.use_regex {
            self.find.clone()
        } else {
            regex::escape(&self.find)
        };
        RegexBuilder::new(&source)
            .case_insensitive(!self.match_case)
            .size_limit(PATTERN_SIZE_LIMIT)
            .build()
            .map_err(|error| error.to_string())
    }

    /// Reserve room for the unchanged extension before expanding any matches.
    pub(super) fn apply(
        &self,
        pattern: &Regex,
        text: &str,
        extension: &str,
    ) -> Result<String, OrganizerConflictNameError> {
        let mut output = NameBuffer {
            text: String::with_capacity(text.len()),
            remaining: MAX_FILENAME_UTF16_UNITS
                .checked_sub(extension.encode_utf16().count())
                .ok_or(OrganizerConflictNameError::TooLong)?,
        };
        let mut end = 0;
        if self.use_regex && self.replacement.contains('$') {
            for captures in pattern.captures_iter(text) {
                let matched = captures.get(0).expect("the full match is always present");
                output.push(&text[end..matched.start()])?;
                output.expand(&captures, &self.replacement)?;
                end = matched.end();
            }
        } else {
            for matched in pattern.find_iter(text) {
                output.push(&text[end..matched.start()])?;
                output.push(&self.replacement)?;
                end = matched.end();
            }
        }
        output.push(&text[end..])?;
        Ok(output.text)
    }
}

struct NameBuffer {
    text: String,
    remaining: usize,
}

impl NameBuffer {
    fn push(&mut self, part: &str) -> Result<(), OrganizerConflictNameError> {
        let units = part.encode_utf16().take(self.remaining + 1).count();
        self.remaining = self
            .remaining
            .checked_sub(units)
            .ok_or(OrganizerConflictNameError::TooLong)?;
        self.text.push_str(part);
        Ok(())
    }

    fn expand(
        &mut self,
        captures: &Captures<'_>,
        replacement: &str,
    ) -> Result<(), OrganizerConflictNameError> {
        // Expand one regex reference at a time. Even a single match can
        // otherwise repeat a capture an unbounded number of times.
        static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\$(?:\$|\{[^}]*\}|[0-9A-Za-z_]+)").expect("valid capture reference")
        });
        let mut value = String::new();
        let mut end = 0;
        for reference in REFERENCE.find_iter(replacement) {
            self.push(&replacement[end..reference.start()])?;
            value.clear();
            captures.expand(reference.as_str(), &mut value);
            self.push(&value)?;
            end = reference.end();
        }
        self.push(&replacement[end..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(find: &str, replacement: &str) -> ReplaceOptions {
        ReplaceOptions {
            find: find.into(),
            replacement: replacement.into(),
            ..Default::default()
        }
    }

    fn run(options: &ReplaceOptions, text: &str) -> String {
        let pattern = options.pattern().unwrap().unwrap();
        options.apply(&pattern, text, "").unwrap()
    }

    #[test]
    fn plain_text_replaces_every_occurrence_ignoring_case_by_default() {
        let options = options("draft", "final");
        assert_eq!(run(&options, "Draft notes draft"), "final notes final");
    }

    #[test]
    fn plain_text_treats_symbols_and_dollars_literally() {
        let options = options("(1)", "$1");
        assert_eq!(run(&options, "photo (1)"), "photo $1");
    }

    #[test]
    fn match_case_limits_the_matches() {
        let mut options = options("draft", "final");
        options.match_case = true;
        assert_eq!(run(&options, "Draft notes draft"), "Draft notes final");
    }

    #[test]
    fn regex_replacements_expand_groups() {
        let mut options = options(r"(?<show>.+) - S(\d+)E(\d+)", "${show} ${2}x${3}");
        options.use_regex = true;
        assert_eq!(run(&options, "Show Name - S01E02"), "Show Name 01x02");
    }

    #[test]
    fn braces_separate_a_group_number_from_the_text_after_it() {
        let mut options = options(r"(\d+)", "${1}_x");
        options.use_regex = true;
        assert_eq!(run(&options, "take 7"), "take 7_x");
    }

    #[test]
    fn bounded_expansion_follows_regex_capture_and_dollar_rules() {
        let mut options = options(r"(?<part>a)(b)?", "");
        options.use_regex = true;
        let pattern = options.pattern().unwrap().unwrap();
        for replacement in [
            "$$:$0:$part:${2}x:$missing",
            "$1x-${1}x-$$$1",
            "${missing} $ ${part",
            "${part}${1}_$2",
        ] {
            options.replacement = replacement.into();
            assert_eq!(
                run(&options, "a-ab"),
                pattern.replace_all("a-ab", replacement)
            );
        }
    }

    #[test]
    fn replacement_budget_counts_utf16_and_the_unchanged_extension() {
        let mut options = options("x", &"😀".repeat(125));
        let pattern = options.pattern().unwrap().unwrap();
        let name = options.apply(&pattern, "ax", ".txt").unwrap();
        assert_eq!(name.encode_utf16().count(), 251);
        options.replacement.push('b');
        assert_eq!(
            options.apply(&pattern, "ax", ".txt"),
            Err(OrganizerConflictNameError::TooLong)
        );
        assert!(options.apply(&pattern, "ax", "").is_ok());
    }

    #[test]
    fn invalid_regex_reports_an_error_and_plain_text_does_not() {
        let mut options = options("[", "");
        assert!(options.error().is_none());
        options.use_regex = true;
        assert!(options.error().is_some());
        options.refresh();
        assert!(options.error().is_some());
    }

    #[test]
    fn empty_find_has_no_pattern() {
        assert!(matches!(options("", "x").pattern(), Ok(None)));
    }

    #[test]
    fn refresh_follows_option_changes() {
        let mut options = options("a", "b");
        options.refresh();
        options.find = "c".into();
        // The stale compiled pattern must not be used.
        assert_eq!(run(&options, "abc"), "abb");
        options.refresh();
        assert_eq!(run(&options, "abc"), "abb");
    }
}
