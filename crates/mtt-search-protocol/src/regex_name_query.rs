use pcre2_oxide::raw::{
    compile, match_pattern, Code, CompileContext, MatchContext, MatchData, PCRE2_AUTO_CALLOUT,
    PCRE2_CASELESS, PCRE2_ERROR_CALLOUT, PCRE2_ERROR_NOMATCH, PCRE2_UCP, PCRE2_UTF,
};
use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use crate::MAX_QUERY_TEXT_LEN;

pub const INVALID_REGEX: &str = "Invalid regular expression";
pub const REGEX_MATCH_FAILED: &str = "Regular expression matching did not complete";
const MAX_CALLOUTS_PER_NAME: u32 = 25_000;

/// One compiled PCRE2 pattern and the scratch space reused for each name.
pub struct RegexNameQuery {
    code: Code,
    context: MatchContext,
    data: MatchData,
    callouts: Arc<AtomicU32>,
}

impl RegexNameQuery {
    pub fn new(pattern: &str) -> Result<Self, &'static str> {
        if pattern.is_empty() || pattern.len() > MAX_QUERY_TEXT_LEN {
            return Err(INVALID_REGEX);
        }

        let mut compile_context = CompileContext::new();
        compile_context.set_parens_nest_limit(64);
        compile_context.set_max_pattern_compiled_length(1_048_576);
        // Everything's filename regex also matches Unicode digits with \d.
        let code = compile(
            pattern.as_bytes(),
            PCRE2_CASELESS | PCRE2_UTF | PCRE2_UCP | PCRE2_AUTO_CALLOUT,
            Some(&compile_context),
        )
        .map_err(|_| INVALID_REGEX)?;

        let mut context = MatchContext::new();
        // PCRE2's work counter resets at each candidate start position.
        context.set_match_limit(10_000);
        context.set_depth_limit(512);
        context.set_heap_limit(1_024); // KiB

        // Unlike the per-start match limit, this counter covers the whole name.
        let callouts = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&callouts);
        context.set_callout(Some(Arc::new(move |_| {
            if count.fetch_add(1, Ordering::Relaxed) >= MAX_CALLOUTS_PER_NAME {
                PCRE2_ERROR_CALLOUT
            } else {
                0
            }
        })));
        Ok(Self {
            code,
            context,
            // Only the overall match is needed; backreferences still work.
            data: MatchData::new(1),
            callouts,
        })
    }

    pub fn matches(&mut self, name: &str) -> Result<bool, &'static str> {
        self.find(name).map(|found| found.is_some())
    }

    /// Byte range of the first match in `name`; may be empty (`^`, lookarounds).
    pub fn find(&mut self, name: &str) -> Result<Option<Range<usize>>, &'static str> {
        self.callouts.store(0, Ordering::Relaxed);
        match match_pattern(
            &self.code,
            name.as_bytes(),
            0,
            0,
            &mut self.data,
            Some(&self.context),
        ) {
            result if result >= 0 => {
                let ovector = self.data.ovector();
                // Never trust the offsets to form a valid slice of `name`.
                let start = ovector[0].min(name.len());
                let end = ovector[1].clamp(start, name.len());
                Ok(Some(start..end))
            }
            PCRE2_ERROR_NOMATCH => Ok(None),
            _ => Err(REGEX_MATCH_FAILED),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_uses_the_original_name_and_supports_unicode_and_case_flags() {
        let mut matcher = RegexNameQuery::new(r"^café (?-i:A)\.(mp4|mkv)$").unwrap();
        assert_eq!(matcher.matches("CAFÉ A.MKV"), Ok(true));
        assert_eq!(matcher.matches("CAFÉ a.MKV"), Ok(false));
        assert_eq!(matcher.matches("CAFÉ A.MKV.bak"), Ok(false));
        assert_eq!(
            RegexNameQuery::new(" ").unwrap().matches("file name"),
            Ok(true)
        );
    }

    #[test]
    fn find_reports_the_byte_range_of_the_first_match() {
        let mut matcher = RegexNameQuery::new(r"s\d+e\d+").unwrap();
        let name = "Café S01E02.mkv";
        let range = matcher.find(name).unwrap().unwrap();
        assert_eq!(&name[range], "S01E02");
        assert_eq!(matcher.find("notes.txt"), Ok(None));
        let mut lookbehind = RegexNameQuery::new(r"(?<=copy-)\w+").unwrap();
        let range = lookbehind.find("copy-file.txt").unwrap().unwrap();
        assert_eq!(&"copy-file.txt"[range], "file");
    }

    #[test]
    fn pcre_lookarounds_and_backreferences_match_file_names() {
        let mut matcher = RegexNameQuery::new(r"(?<=^copy-)(\w+)-\1(?=\.txt$)").unwrap();
        assert_eq!(matcher.matches("copy-file-FILE.txt"), Ok(true));
        assert_eq!(matcher.matches("copy-file-other.txt"), Ok(false));
        assert_eq!(matcher.matches("copy-file-file.txt.bak"), Ok(false));
    }

    #[test]
    fn digit_classes_use_unicode_by_default_like_everything() {
        let mut matcher = RegexNameQuery::new(r"^\d\.txt$").unwrap();
        assert_eq!(matcher.matches("1.txt"), Ok(true));
        assert_eq!(matcher.matches("\u{0661}.txt"), Ok(true));
        assert_eq!(matcher.matches("a.txt"), Ok(false));
    }

    #[test]
    fn invalid_or_oversized_regex_has_a_pattern_free_error() {
        assert!(matches!(RegexNameQuery::new("["), Err(INVALID_REGEX)));
        assert!(matches!(
            RegexNameQuery::new(&"a".repeat(MAX_QUERY_TEXT_LEN + 1)),
            Err(INVALID_REGEX)
        ));
    }

    #[test]
    fn exhausted_backtracking_is_an_error_and_match_data_can_be_reused() {
        let mut matcher = RegexNameQuery::new(r"(*NO_AUTO_POSSESS)^(a+)+\d$").unwrap();
        let expensive_name = format!("{}x", "a".repeat(64));
        assert_eq!(matcher.matches(&expensive_name), Err(REGEX_MATCH_FAILED));
        assert_eq!(matcher.matches("aa1"), Ok(true));
        assert_eq!(matcher.matches("file.txt"), Ok(false));
    }

    #[test]
    fn unanchored_matching_shares_one_budget_across_start_positions() {
        let name = "a".repeat(245) + ".txt";
        let anchored = r"(*NO_START_OPT)^(?:a|aa){9}(?=b)";
        let unanchored = r"(*NO_START_OPT)(?:a|aa){9}(?=b)";
        assert_eq!(
            RegexNameQuery::new(anchored).unwrap().matches(&name),
            Ok(false)
        );
        let mut matcher = RegexNameQuery::new(unanchored).unwrap();
        assert_eq!(matcher.matches(&name), Err(REGEX_MATCH_FAILED));
        assert_eq!(matcher.matches("aaaaaaaaab.txt"), Ok(true));
    }
}
