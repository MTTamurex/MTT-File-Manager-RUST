use memchr::memmem::Finder;
use mtt_search_protocol::name_query::NameQuery;
use mtt_search_protocol::search_pattern::{RegexNameQuery, SearchMode, SearchPattern};

use super::matches_all_tokens;

/// File name matcher for one query, reused across every record of a scan.
///
/// ASCII names are lowercased into a reusable buffer and matched with SIMD
/// `memmem` finders; other names use the Unicode-safe fallback.
pub(crate) enum QueryMatcher {
    Text(TextMatcher),
    Regex(Box<RegexNameQuery>),
}

pub(crate) struct TextMatcher {
    masks: Option<NameQuery>,
    tokens: Vec<String>,
    finders: Vec<Finder<'static>>,
    ascii_tokens: bool,
    lowercase: Vec<u8>,
}

impl QueryMatcher {
    pub(crate) fn new(pattern: SearchPattern<'_>) -> Result<Option<Self>, String> {
        if pattern.is_empty() {
            return Ok(None);
        }
        match pattern.mode {
            SearchMode::Text => Ok(TextMatcher::new(pattern.text).map(Self::Text)),
            SearchMode::Regex => RegexNameQuery::new(pattern.text)
                .map(|regex| Some(Self::Regex(Box::new(regex))))
                .map_err(str::to_owned),
        }
    }

    pub(crate) fn progress_check_interval(&self, text_interval: usize) -> usize {
        match self {
            Self::Text(_) => text_interval,
            Self::Regex(_) => 128,
        }
    }

    pub(crate) fn matches(
        &mut self,
        name: &str,
        passes_filter: impl FnOnce() -> bool,
    ) -> Result<bool, &'static str> {
        match self {
            Self::Text(text) => Ok(text.matches(name) && passes_filter()),
            Self::Regex(regex) if passes_filter() => regex.matches(name),
            Self::Regex(_) => Ok(false),
        }
    }
}

impl TextMatcher {
    /// `None` when the query has no search terms.
    pub(crate) fn new(query: &str) -> Option<Self> {
        let tokens: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        if tokens.is_empty() {
            return None;
        }
        Some(Self {
            masks: NameQuery::uses_masks_or_alternatives(query).then(|| NameQuery::new(query)),
            finders: tokens
                .iter()
                .map(|term| Finder::new(term.as_bytes()).into_owned())
                .collect(),
            ascii_tokens: tokens.iter().all(|term| term.is_ascii()),
            tokens,
            lowercase: Vec::with_capacity(512),
        })
    }

    pub(crate) fn matches(&mut self, name: &str) -> bool {
        if !name.is_ascii() {
            return match &self.masks {
                Some(masks) => masks.matches(name),
                None => matches_all_tokens(name, &self.tokens),
            };
        }

        self.lowercase.clear();
        self.lowercase.extend_from_slice(name.as_bytes());
        self.lowercase.make_ascii_lowercase();
        if let Some(masks) = &self.masks {
            return masks.matches_lowercase(std::str::from_utf8(&self.lowercase).expect("ASCII"));
        }
        self.ascii_tokens
            && self
                .finders
                .iter()
                .all(|finder| finder.find(&self.lowercase).is_some())
    }
}
