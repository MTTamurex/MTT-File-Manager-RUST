use super::{catalog, SettingsSection};
use crate::app::command_palette::search::normalize;
use crate::app::shortcuts::{ShortcutAction, ShortcutBindings};
use crate::ui::components::settings_window::sidebar::ENTRIES;
use crate::ui::components::{
    language_settings::LANGUAGES, startup_date_settings::DATE_FORMAT_LABELS,
};
use rust_i18n::t;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Destination {
    pub section: SettingsSection,
    pub key: &'static str,
    pub parent: Option<&'static str>,
}

#[derive(Clone)]
pub(super) struct Entry {
    pub destination: Destination,
    pub title: String,
    pub path: String,
    label: String,
    location: String,
    terms: Vec<String>,
}

fn starts_word(text: &str, term: &str) -> bool {
    text.match_indices(term)
        .any(|(start, _)| !text[..start].ends_with(char::is_alphanumeric))
}

impl Entry {
    /// Prefer titles and exact choices, but rank a word in a description
    /// above a fragment inside a title (e.g. "RAR" inside "Lembrar").
    /// A term shared by the title and group also helps disambiguate results.
    fn score(&self, query: &str) -> Option<usize> {
        if self.label == query {
            return Some(0);
        }
        if self.label.starts_with(query) {
            return Some(1);
        }
        if starts_word(&self.label, query) {
            return Some(if self.location.contains(query) { 2 } else { 3 });
        }
        if self.terms.iter().any(|term| term == query) {
            return Some(4);
        }
        let mut score = 5;
        for word in query.split_whitespace() {
            score += match (
                starts_word(&self.label, word),
                starts_word(&self.location, word),
            ) {
                (true, true) => 0,
                (true, false) => 1,
                (false, true) => 2,
                _ if self.terms.iter().any(|term| starts_word(term, word)) => 4,
                _ if self.label.contains(word) => 5,
                _ if self.location.contains(word) => 6,
                _ if self.terms.iter().any(|term| term.contains(word)) => 7,
                _ => return None,
            };
        }
        Some(score)
    }
}

fn entries(locale: &str, shortcuts: &ShortcutBindings, editing_rule: bool) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (section_key, _, section) in ENTRIES {
        let category = t!(section_key, locale = locale);
        let mut add = |key, parent, path: String, related: &[&str]| {
            let title = t!(key, locale = locale).into_owned();
            let mut terms: Vec<_> = related
                .iter()
                .map(|&other| normalize(&t!(other, locale = locale)))
                .collect();
            // These choices use the same labels in every UI language.
            match key {
                "settings.language" => {
                    terms.extend(LANGUAGES.iter().map(|&(_, name)| normalize(name)))
                }
                "settings.date_format" => terms.extend(DATE_FORMAT_LABELS.map(normalize)),
                _ => {}
            }
            entries.push(Entry {
                destination: Destination {
                    section,
                    key,
                    parent,
                },
                label: normalize(&title),
                location: normalize(&path),
                terms,
                title,
                path,
            });
        };
        for &(group, rows) in catalog::groups(section) {
            let group = match group {
                "organizer.new_rule" if editing_rule => "organizer.edit_rule",
                other => other,
            };
            let path = if group.is_empty() {
                category.to_string()
            } else {
                format!("{category}  ›  {}", t!(group, locale = locale))
            };
            for &(key, related) in rows {
                add(key, None, path.clone(), related);
                for &(child, terms) in catalog::children(key) {
                    let nested = format!("{path}  ›  {}", t!(key, locale = locale));
                    add(child, Some(key), nested, terms);
                }
            }
        }
        if section == SettingsSection::Shortcuts {
            for action in ShortcutAction::CONFIGURABLE {
                let path = format!("{category}  ›  {}", shortcuts.label(action));
                add(
                    action.translation_key(),
                    None,
                    path,
                    &["settings.group_shortcut_bindings"],
                );
            }
        }
    }
    entries
}

/// Built on the first nonempty query. While typing, only the query needs
/// normalization. Equal scores retain the order of the sidebar and its rows.
#[derive(Clone, Default)]
pub(super) struct Results {
    locale: String,
    shortcuts: ShortcutBindings,
    editing_rule: bool,
    entries: Vec<Entry>,
    query: String,
    matches: Vec<usize>,
}

impl Results {
    pub fn update(
        &mut self,
        query: &str,
        locale: &str,
        shortcuts: &ShortcutBindings,
        editing_rule: bool,
    ) -> bool {
        if self.locale != locale
            || &self.shortcuts != shortcuts
            || self.editing_rule != editing_rule
        {
            self.entries = entries(locale, shortcuts, editing_rule);
            locale.clone_into(&mut self.locale);
            self.shortcuts.clone_from(shortcuts);
            self.editing_rule = editing_rule;
        } else if self.query == query {
            return false;
        }
        query.clone_into(&mut self.query);
        let normalized = normalize(query);
        let query = normalized.trim();
        self.matches.clear();
        if !query.is_empty() {
            let mut ranked: Vec<_> = self
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| Some((entry.score(query)?, i)))
                .collect();
            ranked.sort_unstable();
            self.matches.extend(ranked.into_iter().map(|(_, i)| i));
        }
        true
    }

    pub fn clear(&mut self) {
        self.query.clear();
        self.matches.clear();
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &Entry> {
        self.matches.iter().map(|&i| &self.entries[i])
    }
}

#[cfg(test)]
mod tests;
