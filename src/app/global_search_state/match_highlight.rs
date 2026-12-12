//! Which part of each result name matched the query, for highlighting.
//!
//! Uses the same matcher as the search (MTT and Everything both match names
//! with `NameQuery`; MTT regexes use PCRE2), so a highlight never claims a
//! reason for the match that the engine did not use.

use lru::LruCache;
use mtt_search_protocol::search_pattern::{NameMatcher, SearchMode, SearchPattern};
use std::num::NonZeroUsize;
use std::ops::Range;
use std::sync::Arc;

/// A few screens of rows; names are only looked up for visible rows.
const CACHE_CAPACITY: usize = 512;

pub(crate) type MatchRanges = Arc<[Range<usize>]>;

pub(crate) struct MatchHighlighter {
    query: String,
    mode: SearchMode,
    matcher: Option<NameMatcher>,
    cache: LruCache<String, MatchRanges>,
}

impl Default for MatchHighlighter {
    fn default() -> Self {
        Self {
            query: String::new(),
            mode: SearchMode::Text,
            matcher: None,
            cache: LruCache::new(NonZeroUsize::new(CACHE_CAPACITY).expect("non-zero capacity")),
        }
    }
}

impl MatchHighlighter {
    /// Byte ranges of `name` matched by `query`. Empty when the engine's
    /// matching cannot be reproduced here, such as Everything's own regex.
    pub(crate) fn ranges(&mut self, query: &str, mode: SearchMode, name: &str) -> MatchRanges {
        if self.query != query || self.mode != mode {
            self.query.clear();
            self.query.push_str(query);
            self.mode = mode;
            self.cache.clear();
            let pattern = SearchPattern { text: query, mode };
            self.matcher = (!pattern.is_empty())
                .then(|| pattern.compile().ok())
                .flatten();
        }
        let Some(matcher) = self.matcher.as_mut() else {
            return Arc::from([]);
        };
        if let Some(ranges) = self.cache.get(name) {
            return Arc::clone(ranges);
        }
        let ranges: MatchRanges = matcher.match_ranges(name).into();
        self.cache.put(name.to_owned(), Arc::clone(&ranges));
        ranges
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_follow_the_current_query_and_mode() {
        let mut highlighter = MatchHighlighter::default();
        let name = "Show Name - S01E01.mkv";
        let ranges = highlighter.ranges("name", SearchMode::Text, name);
        assert_eq!(&name[ranges[0].clone()], "Name");
        assert_eq!(ranges.len(), 1);
        let ranges = highlighter.ranges(r"s\d+e\d+", SearchMode::Regex, name);
        assert_eq!(&name[ranges[0].clone()], "S01E01");
        assert_eq!(ranges.len(), 1);
        assert!(highlighter.ranges("[", SearchMode::Regex, name).is_empty());
        assert!(highlighter.ranges("  ", SearchMode::Text, name).is_empty());
    }
}
