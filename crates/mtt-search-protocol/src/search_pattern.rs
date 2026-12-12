use crate::name_query::NameQuery;
pub use crate::regex_name_query::{RegexNameQuery, INVALID_REGEX, REGEX_MATCH_FAILED};
pub const REGEX_UNSUPPORTED: &str = "Search service does not support regular expressions";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchMode {
    #[default]
    Text,
    Regex,
}

#[derive(Clone, Copy)]
pub struct SearchPattern<'a> {
    pub text: &'a str,
    pub mode: SearchMode,
}

impl<'a> From<&'a str> for SearchPattern<'a> {
    fn from(text: &'a str) -> Self {
        Self {
            text,
            mode: SearchMode::Text,
        }
    }
}

impl SearchPattern<'_> {
    pub fn is_empty(self) -> bool {
        match self.mode {
            SearchMode::Text => self.text.trim().is_empty(),
            SearchMode::Regex => self.text.is_empty(),
        }
    }

    pub fn compile(self) -> Result<NameMatcher, &'static str> {
        match self.mode {
            SearchMode::Text => Ok(NameMatcher::Text(NameQuery::new(self.text))),
            SearchMode::Regex => {
                RegexNameQuery::new(self.text).map(|regex| NameMatcher::Regex(Box::new(regex)))
            }
        }
    }
}

pub enum NameMatcher {
    Text(NameQuery),
    Regex(Box<RegexNameQuery>),
}

impl NameMatcher {
    pub fn matches(&mut self, name: &str) -> Result<bool, &'static str> {
        match self {
            Self::Text(query) => Ok(query.matches(name)),
            Self::Regex(query) => query.matches(name),
        }
    }

    /// Byte ranges of `name` that explain the match, for highlighting.
    pub fn match_ranges(&mut self, name: &str) -> Vec<std::ops::Range<usize>> {
        match self {
            Self::Text(query) => query.match_ranges(name),
            Self::Regex(query) => query
                .find(name)
                .ok()
                .flatten()
                .filter(|range| !range.is_empty())
                .into_iter()
                .collect(),
        }
    }
}
