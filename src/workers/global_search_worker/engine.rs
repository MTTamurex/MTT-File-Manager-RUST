use crate::infrastructure::everything_search::Unavailable;

pub(crate) const ENGINE_PREFERENCE: &str = "global_search_engine";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum SearchEngine {
    #[default]
    Mtt,
    Everything,
}

impl SearchEngine {
    pub(crate) fn from_preference(value: Option<&str>) -> Self {
        if value == Some("everything") {
            Self::Everything
        } else {
            Self::Mtt
        }
    }

    pub(crate) fn preference_value(self) -> &'static str {
        match self {
            Self::Mtt => "mtt",
            Self::Everything => "everything",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchSource {
    #[default]
    Mtt,
    Everything,
    MttFallback(Unavailable),
}

impl From<SearchEngine> for SearchSource {
    fn from(engine: SearchEngine) -> Self {
        match engine {
            SearchEngine::Mtt => Self::Mtt,
            SearchEngine::Everything => Self::Everything,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_is_opt_in_and_round_trips_through_preferences() {
        assert_eq!(SearchEngine::from_preference(None), SearchEngine::Mtt);
        assert_eq!(
            SearchEngine::from_preference(Some("unknown")),
            SearchEngine::Mtt
        );
        assert_eq!(
            SearchEngine::from_preference(Some(SearchEngine::Everything.preference_value())),
            SearchEngine::Everything,
        );
    }
}
