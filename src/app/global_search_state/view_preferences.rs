//! Saved layout choices of the Global Search window. They change only how
//! results are shown, never which results a search returns.

use std::collections::HashMap;

const FILTERS_PANEL_KEY: &str = "global_search_filters_panel";
const COMPACT_ROWS_KEY: &str = "global_search_compact_rows";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ViewPreferences {
    /// The advanced filter side panel is shown. Hiding it keeps the filters.
    pub(crate) filters_panel_visible: bool,
    /// Results use one-line rows instead of two-line rows.
    pub(crate) compact_rows: bool,
}

impl Default for ViewPreferences {
    fn default() -> Self {
        Self {
            filters_panel_visible: true,
            compact_rows: false,
        }
    }
}

impl ViewPreferences {
    pub(crate) fn load(prefs: &HashMap<String, String>) -> Self {
        let defaults = Self::default();
        let flag = |key: &str, default: bool| {
            prefs
                .get(key)
                .map_or(default, |value| value.as_str() == "true")
        };
        Self {
            filters_panel_visible: flag(FILTERS_PANEL_KEY, defaults.filters_panel_visible),
            compact_rows: flag(COMPACT_ROWS_KEY, defaults.compact_rows),
        }
    }

    pub(crate) fn append_preferences(self, prefs: &mut Vec<(&'static str, String)>) {
        prefs.push((FILTERS_PANEL_KEY, self.filters_panel_visible.to_string()));
        prefs.push((COMPACT_ROWS_KEY, self.compact_rows.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_defaults_to_the_panel_with_comfortable_rows() {
        assert_eq!(
            ViewPreferences::load(&HashMap::new()),
            ViewPreferences::default()
        );
        let saved = ViewPreferences {
            filters_panel_visible: false,
            compact_rows: true,
        };
        let mut prefs = Vec::new();
        saved.append_preferences(&mut prefs);
        let map = prefs
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
        assert_eq!(ViewPreferences::load(&map), saved);
    }
}
