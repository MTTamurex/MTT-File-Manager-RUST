//! Find and replace in filenames, as plain text or as a regular expression.

use regex::{NoExpand, Regex, RegexBuilder};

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

    /// Replaces every match of `pattern` in `text`. A regular expression may
    /// refer to groups as `$1` or `${name}`; plain text is inserted as is.
    pub(crate) fn apply(&self, pattern: &Regex, text: &str) -> String {
        if self.use_regex {
            pattern.replace_all(text, self.replacement.as_str())
        } else {
            pattern.replace_all(text, NoExpand(&self.replacement))
        }
        .into_owned()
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
        options.apply(&pattern, text)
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
