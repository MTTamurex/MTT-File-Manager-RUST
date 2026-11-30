use memchr::memmem::Finder;
use mtt_search_protocol::name_query::NameQuery;

use super::matches_all_tokens;

/// File name matcher for one query, reused across every record of a scan.
///
/// ASCII names are lowercased into a reusable buffer and matched with SIMD
/// `memmem` finders; other names use the Unicode-safe fallback.
pub(crate) struct QueryMatcher {
    masks: Option<NameQuery>,
    tokens: Vec<String>,
    finders: Vec<Finder<'static>>,
    ascii_tokens: bool,
    lowercase: Vec<u8>,
}

impl QueryMatcher {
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
