//! Exact windows of Everything results: the rows a scrolled list shows, read
//! straight from Everything's in-memory index in its own order. Nothing is
//! re-checked here; what Everything returns is the result.

use std::path::Path;
use std::time::Instant;

use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};
use mtt_search_protocol::{SearchFilter, SearchResultItem};

use super::protocol::{Fields, Sort};
use super::transport::{find_instance, Instance, ReplyWindow};
use super::{Interrupted, Unavailable};
use crate::application::grouping::{unix_to_local_date, CivilDate};

/// What to ask Everything: the user's text in Everything syntax and the
/// app's filters as Everything terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WindowQuery {
    pub(crate) text: String,
    pub(crate) mode: SearchMode,
    pub(crate) filter: SearchFilter,
    pub(crate) created: (Option<u64>, Option<u64>),
    pub(crate) sort: Sort,
}

pub(crate) struct WindowRow {
    pub(crate) item: SearchResultItem,
    pub(crate) created: Option<u64>,
    pub(crate) modified: Option<u64>,
}

pub(crate) struct Window {
    pub(crate) rows: Vec<WindowRow>,
    /// Everything's count of every result of the query.
    pub(crate) total: u32,
}

impl WindowQuery {
    /// The Everything search text, or `None` when the query cannot be
    /// expressed for Everything alone: a regex combined with filters (the
    /// regex flag would apply to the filter terms too), or an extension that
    /// Everything's syntax cannot carry.
    pub(crate) fn search_text(&self) -> Option<String> {
        let terms = filter_terms(&self.filter, self.created)?;
        if terms.is_empty() {
            return Some(self.text.clone());
        }
        if self.mode == SearchMode::Regex {
            return None;
        }
        // Group the user's text so its own `|` stays inside it.
        Some(format!("<{}> {}", self.text, terms.join(" ")))
    }

    fn fields(&self) -> Fields {
        Fields {
            created: self.created != (None, None),
            modified: true,
        }
    }
}

/// Everything terms for the app's filters. Folders pass the size filter, as
/// in the MTT engine.
fn filter_terms(filter: &SearchFilter, created: (Option<u64>, Option<u64>)) -> Option<Vec<String>> {
    let mut terms = Vec::new();
    if let Some(drive) = filter.drive.filter(char::is_ascii_alphabetic) {
        terms.push(format!("{drive}:"));
    }
    if let Some(is_dir) = filter.is_dir {
        terms.push(if is_dir { "folder:*" } else { "file:*" }.to_owned());
    }
    if !filter.extensions.is_empty() {
        // `;` separates extensions and spaces or operators would end the
        // term; dropping such an extension would widen the results.
        if !filter.extensions.iter().all(|extension| {
            !extension.is_empty() && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        }) {
            return None;
        }
        terms.push(format!("ext:{}", filter.extensions.join(";")));
    }
    let size = match (filter.min_size, filter.max_size) {
        (Some(min), Some(max)) => Some(format!("size:{min}..{max}")),
        (Some(min), None) => Some(format!("size:>={min}")),
        (None, Some(max)) => Some(format!("size:<={max}")),
        (None, None) => None,
    };
    if let Some(size) = size.filter(|_| filter.is_dir != Some(true)) {
        terms.push(format!("<folder:|{size}>"));
    }
    let date = |timestamp: u64| unix_to_local_date(timestamp).map(iso_date);
    match (created.0.and_then(date), created.1.and_then(date)) {
        (Some(after), Some(before)) => terms.push(format!("dc:{after}..{before}")),
        (Some(after), None) => terms.push(format!("dc:>={after}")),
        (None, Some(before)) => terms.push(format!("dc:<={before}")),
        (None, None) => {}
    }
    Some(terms)
}

fn iso_date(date: CivilDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

/// The Everything instance and reply window kept by the thread that asks.
#[derive(Default)]
pub(crate) struct Session {
    instance: Option<Instance>,
    reply: Option<ReplyWindow>,
}

impl Session {
    pub(crate) fn fetch(
        &mut self,
        query: &WindowQuery,
        offset: u32,
        count: u32,
        deadline: Instant,
        cancelled: impl Fn() -> bool,
    ) -> Result<Window, Interrupted> {
        if cancelled() {
            return Err(Interrupted::Cancelled);
        }
        let text = query
            .search_text()
            .ok_or(Interrupted::Pattern("Not supported by Everything alone"))?;
        let instance = match self.instance.filter(|instance| instance.current()) {
            Some(instance) => instance,
            None => *self.instance.insert(find_instance(deadline)?),
        };
        if self.reply.is_none() {
            self.reply = Some(ReplyWindow::new(count as usize).ok_or(Unavailable::Unresponsive)?);
        }
        let reply = self.reply.as_ref().ok_or(Unavailable::Unresponsive)?;
        let pattern = SearchPattern {
            text: &text,
            mode: query.mode,
        };
        let batch = reply
            .window(
                instance,
                pattern,
                offset,
                count,
                query.fields(),
                query.sort,
                deadline,
                &cancelled,
            )
            .inspect_err(|error| {
                // A replacement query on the same reply window cancels the old
                // search in Everything. Keep the instance so it can be sent
                // without probing the busy server first.
                if *error != Interrupted::Cancelled {
                    self.instance = None;
                }
            })?;
        Ok(Window {
            rows: batch.entries.into_iter().map(row).collect(),
            total: batch.total,
        })
    }
}

fn row(entry: super::protocol::Entry) -> WindowRow {
    let full_path = entry.path.to_string_lossy().into_owned();
    let name = Path::new(&full_path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| full_path.clone());
    WindowRow {
        item: SearchResultItem {
            name,
            full_path,
            is_dir: entry.is_dir,
            size: if entry.is_dir {
                0
            } else {
                entry.size.unwrap_or(0)
            },
        },
        created: entry.created,
        modified: entry.modified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(text: &str, mode: SearchMode, filter: SearchFilter) -> WindowQuery {
        WindowQuery {
            text: text.into(),
            mode,
            filter,
            created: (None, None),
            sort: Sort::NameAscending,
        }
    }

    #[test]
    fn plain_text_goes_to_everything_unchanged() {
        let text = r#"gi | "red apple" ext:mp4 path:docs"#;
        assert_eq!(
            query(text, SearchMode::Text, SearchFilter::default()).search_text(),
            Some(text.to_owned())
        );
    }

    #[test]
    fn filters_follow_the_grouped_text() {
        let filter = SearchFilter {
            is_dir: Some(false),
            extensions: vec!["jpg".into(), "png".into()],
            drive: Some('D'),
            min_size: Some(1024),
            max_size: None,
        };
        assert_eq!(
            query("a | b", SearchMode::Text, filter).search_text(),
            Some("<a | b> D: file:* ext:jpg;png <folder:|size:>=1024>".to_owned())
        );
    }

    #[test]
    fn an_extension_everything_cannot_carry_needs_the_loaded_list() {
        let filter = SearchFilter {
            extensions: vec!["mp4".into(), "my ext".into()],
            ..SearchFilter::default()
        };
        assert_eq!(query("x", SearchMode::Text, filter).search_text(), None);
    }

    #[test]
    fn a_folder_search_ignores_the_size_filter() {
        let filter = SearchFilter {
            is_dir: Some(true),
            max_size: Some(5),
            ..SearchFilter::default()
        };
        assert_eq!(
            query("x", SearchMode::Text, filter).search_text(),
            Some("<x> folder:*".to_owned())
        );
    }

    #[test]
    fn regex_needs_no_filters_to_run_on_everything_alone() {
        assert_eq!(
            query("^a.*b$", SearchMode::Regex, SearchFilter::default()).search_text(),
            Some("^a.*b$".to_owned())
        );
        let filter = SearchFilter {
            drive: Some('C'),
            ..SearchFilter::default()
        };
        assert_eq!(query("^a", SearchMode::Regex, filter).search_text(), None);
    }

    #[test]
    fn created_dates_become_an_everything_date_range() {
        let mut query = query("x", SearchMode::Text, SearchFilter::default());
        // Noon UTC stays on the same calendar day in every time zone but
        // the extremes, which no CI runs in.
        query.created = (Some(1_700_049_600), None);
        let text = query.search_text().unwrap();
        assert!(text.starts_with("<x> dc:>=2023-11-1"), "{text}");
        query.created = (Some(1_700_049_600), Some(1_700_049_600));
        assert!(query.search_text().unwrap().contains(".."));
        assert!(query.fields().created && query.fields().modified);
    }
}
