use std::path::{Component, Path, Prefix};

use mtt_search_protocol::name_query::NameQuery;
use mtt_search_protocol::SearchResultItem;

use crate::app::global_search_state::service_filter::item_matches;
use crate::domain::file_tag::tag_ids_for_path;
use crate::ui::global_search_overlay::filters::created_date_matches;
use crate::workers::tagged_results_worker::tag_filter_matches_ids;

use super::{protocol::Entry, Filters, TagFilter};

/// Narrow candidates with quoted literal terms; the MTT matcher remains authoritative.
pub(super) fn index_query(query: &NameQuery, filters: &Filters) -> String {
    let names = index_names(query);
    let mut terms = Vec::new();
    if !names.is_empty() {
        terms.push(format!("<{names}>"));
    }
    terms.extend(filter_terms(filters));
    terms.join(" ")
}

/// Everything terms each result must satisfy, from the non-name filters.
pub(super) fn filter_terms(filters: &Filters) -> Vec<String> {
    let filter = &filters.file;
    let mut terms = Vec::new();
    if let Some(names) = filters.tags.as_ref().and_then(tagged_names) {
        terms.push(names);
    }
    terms.extend(super::drive_term(filter.drives));
    if !filter.extensions.is_empty()
        && filter
            .extensions
            .iter()
            .all(|ext| !ext.is_empty() && ext.bytes().all(|byte| byte.is_ascii_alphanumeric()))
    {
        let extension = format!("ext:{}", filter.extensions.join(";"));
        terms.push(if filter.is_dir == Some(false) {
            extension
        } else {
            // The MTT extension filter also accepts matching directory names.
            format!("<folder:|{extension}>")
        });
    }
    if filter.is_dir != Some(true) {
        let min = filter.min_size.and_then(|value| i64::try_from(value).ok());
        let max = filter.max_size.and_then(|value| i64::try_from(value).ok());
        let size = match (min, max) {
            (Some(min), Some(max)) if min == max => format!("size:{min}"),
            (Some(min), Some(max)) => format!("size:{min}..{max}"),
            (Some(min), None) => format!("size:>={min}"),
            (None, Some(max)) => format!("size:<={max}"),
            (None, None) => String::new(),
        };
        if !size.is_empty() {
            // Directories bypass the size filter. Keep unknown sizes as
            // candidates so the local metadata fallback can still decide.
            terms.push(format!("<folder:|!size:>=0|{size}>"));
        }
    }
    if let Some(is_dir) = filter.is_dir {
        let kind = if is_dir { "folder:" } else { "file:" };
        // Apply the modifier to the match-all expression explicitly; it
        // otherwise consumes the next term, including a nested union.
        terms.push(format!("{kind}*"));
    }
    terms
}

/// Whether `filter_terms` select exactly what `result_item` accepts, so
/// Everything's total counts the visible results.
pub(super) fn filter_terms_exact(filters: &Filters) -> bool {
    let filter = &filters.file;
    filters.tags.is_none()
        && filters.created == (None, None)
        // Extension terms keep every folder as a candidate.
        && (filter.extensions.is_empty()
            || (filter.is_dir == Some(false)
                && filter.extensions.iter().all(|ext| {
                    !ext.is_empty() && ext.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })))
        // Size terms keep files with unknown sizes as candidates.
        && (filter.is_dir == Some(true) || (filter.min_size.is_none() && filter.max_size.is_none()))
}

fn tagged_names(tags: &TagFilter) -> Option<String> {
    const MAX_TAG_TERMS: usize = 64;
    let mut names = std::collections::BTreeSet::new();
    for (path, ids) in tags.assignments.iter() {
        if !tag_filter_matches_ids(&tags.selection, ids) {
            continue;
        }
        let name = Path::new(path).file_name()?.to_str()?;
        let run = necessary_literal_runs(name).max_by_key(|run| run.len())?;
        names.insert(format!("\"{run}\""));
        if names.len() > MAX_TAG_TERMS {
            return None;
        }
    }
    (!names.is_empty()).then(|| format!("<{}>", names.into_iter().collect::<Vec<_>>().join("|")))
}

fn index_names(query: &NameQuery) -> String {
    let Some(mut branches) = query
        .literal_alternatives()
        .into_iter()
        .map(|alternative| {
            let mut runs: Vec<_> = alternative
                .into_iter()
                .flat_map(literal_run_terms)
                .collect();
            runs.sort_unstable();
            runs.dedup();
            (!runs.is_empty()).then(|| runs.join(" "))
        })
        .collect::<Option<Vec<_>>>()
    else {
        // An unconstrained alternative makes the whole disjunction unconstrained.
        return String::new();
    };
    branches.sort_unstable();
    branches.dedup();
    if branches.len() > 1 {
        for branch in &mut branches {
            if branch.contains(' ') {
                *branch = format!("<{branch}>");
            }
        }
    }
    branches.join("|")
}

/// Everything matches case-insensitively, but two characters lowercase to
/// ASCII that Everything does not fold: the Kelvin sign to `k`, and dotted
/// capital I to `i` + a combining dot (which can only satisfy a trailing `i`).
/// Each literal run becomes an exact term listing those spellings, so
/// Everything returns only real candidates.
const KELVIN_SIGN: char = '\u{212A}';
const DOTTED_CAPITAL_I: char = '\u{130}';
/// Above this many spellings a run is weakened instead (see
/// `necessary_literal_runs`): still correct, only less selective.
const MAX_RUN_SPELLINGS: usize = 16;

fn literal_run_terms(text: &str) -> Vec<String> {
    text.split(|c: char| !is_literal_char(c))
        .filter(|run| !run.is_empty())
        .flat_map(|run| match run_spellings(run) {
            Some(spellings) => vec![quoted_union(&spellings)],
            None => necessary_literal_runs(run)
                .map(|run| format!("\"{run}\""))
                .collect(),
        })
        .collect()
}

fn is_literal_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '(' | ')')
}

/// Every spelling whose lowercase contains `run`, or `None` when there are
/// more than `MAX_RUN_SPELLINGS`.
fn run_spellings(run: &str) -> Option<Vec<String>> {
    let last = run.chars().count().saturating_sub(1);
    let mut spellings = vec![String::new()];
    for (index, c) in run.chars().enumerate() {
        let alternatives: &[char] = match c {
            'k' => &['k', KELVIN_SIGN],
            'i' if index == last => &['i', DOTTED_CAPITAL_I],
            _ => std::slice::from_ref(&c),
        };
        if spellings.len() * alternatives.len() > MAX_RUN_SPELLINGS {
            return None;
        }
        spellings = spellings
            .iter()
            .flat_map(|prefix| {
                alternatives.iter().map(move |alternative| {
                    let mut spelling = prefix.clone();
                    spelling.push(*alternative);
                    spelling
                })
            })
            .collect();
    }
    Some(spellings)
}

fn quoted_union(spellings: &[String]) -> String {
    let quoted: Vec<_> = spellings
        .iter()
        .map(|spelling| format!("\"{spelling}\""))
        .collect();
    if quoted.len() == 1 {
        quoted.concat()
    } else {
        format!("<{}>", quoted.join("|"))
    }
}

fn necessary_literal_runs(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| {
        // Kelvin sign lowercases to `k`.
        c == 'k' || !is_literal_char(c)
    })
    .map(|run| {
        // Dotted capital I lowercases to `i` + a combining dot. It can
        // satisfy a trailing `i`, but never `i` followed by another ASCII
        // character in the same literal run.
        run.strip_suffix('i').unwrap_or(run)
    })
    .filter(|run| !run.is_empty())
}

pub(super) fn result_item(
    entry: &Entry,
    matcher: Option<&NameQuery>,
    filters: &Filters,
) -> Option<SearchResultItem> {
    let path = entry.path.to_str()?;
    let drive = local_drive(path)?;
    let filter = &filters.file;
    if !filter.drives.is_all() && !filter.drives.contains(drive) {
        return None;
    }
    let name = Path::new(path).file_name()?.to_str()?;
    if matcher.is_some_and(|matcher| !matcher.matches(name))
        || filters.tags.as_ref().is_some_and(|filter| {
            let ids = tag_ids_for_path(&filter.assignments, Path::new(path)).unwrap_or_default();
            !tag_filter_matches_ids(&filter.selection, ids)
        })
    {
        return None;
    }
    let is_dir = entry.is_dir;
    if filter.is_dir.is_some_and(|wanted| wanted != is_dir) {
        return None;
    }
    let needs_size = !is_dir && (filter.min_size.is_some() || filter.max_size.is_some());
    let needs_date = filters.created != (None, None);
    let metadata = ((needs_size && entry.size.is_none())
        || (needs_date && entry.created.is_none()))
    .then(|| {
        // Use the verbatim namespace to avoid opening DOS device aliases.
        if path.starts_with(r"\\?\") {
            std::fs::symlink_metadata(path)
        } else {
            std::fs::symlink_metadata(format!(r"\\?\{path}"))
        }
        .ok()
    })
    .flatten();
    let size = if is_dir {
        0
    } else if needs_size {
        entry
            .size
            .or_else(|| metadata.as_ref().map(std::fs::Metadata::len))?
    } else {
        entry.size.unwrap_or_default()
    };
    if !item_matches(filter, name, is_dir, size) {
        return None;
    }
    if needs_date {
        let created = entry.created.or_else(|| {
            metadata
                .as_ref()?
                .created()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|time| time.as_secs())
        })?;
        if !created_date_matches(created, filters.created.0, filters.created.1) {
            return None;
        }
    }
    Some(SearchResultItem {
        name: name.into(),
        full_path: path.into(),
        is_dir,
        size,
    })
}

fn local_drive(path: &str) -> Option<char> {
    let raw = Path::new(path);
    let mut components = raw.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return None;
    };
    let (drive, verbatim) = match prefix.kind() {
        Prefix::Disk(letter) => (letter, false),
        Prefix::VerbatimDisk(letter) => (letter, true),
        _ => return None, // No UNC, device namespaces or arbitrary network paths.
    };
    if components.next() != Some(Component::RootDir)
        || path.contains(['/', '\0'])
        || !components.all(|part| match part {
            Component::Normal(name) => name.to_str().is_some_and(|name| {
                !name.contains([':', '<', '>', '"', '|', '?', '*'])
                    && !name.chars().any(char::is_control)
                    && (verbatim || !name.ends_with([' ', '.']))
            }),
            _ => false,
        })
    {
        return None;
    }
    Some(char::from(drive))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::global_search_state::service_filter::SearchFilter;

    #[test]
    fn safe_filename_candidates_preserve_alternatives_and_literal_operators() {
        let query = |text| index_names(&NameQuery::new(text));
        assert_eq!(query("*.mp4; *.mkv"), "\".mp4\"|<\".mkv\"|\".m\u{212A}v\">");
        assert_eq!(query("red blue;*.pdf"), r#"".pdf"|<"blue" "red">"#);
        assert_eq!(query("report.pdf"), r#""report.pdf""#);
        assert_eq!(query("foo;?"), "");
        assert_eq!(query("AND"), r#""and""#);
        assert_eq!(query("<literal> ext:foo"), r#""ext" "foo" "literal""#);
        assert_eq!(
            query("\u{130}\u{212A}"),
            "<\"i\"|\"\u{130}\"> <\"k\"|\"\u{212A}\">"
        );
    }

    #[test]
    fn keeps_contiguous_ascii_with_internal_i_without_losing_unicode_matches() {
        let query = |text| index_names(&NameQuery::new(text));
        assert_eq!(query("tif"), r#""tif""#);
        assert_eq!(query("*.tif;*.tiff"), r#"".tif"|".tiff""#);
        assert!(!NameQuery::new("tif").matches("tİf"));
        assert!(NameQuery::new("ti").matches("tİ"));
        // Exact spellings instead of a weaker candidate: "ti" no longer
        // asks Everything for every name containing "t".
        assert_eq!(query("ti"), "<\"ti\"|\"t\u{130}\">");
        assert_eq!(query("ti*f"), "\"f\" <\"ti\"|\"t\u{130}\">");
        assert_eq!(query("ii"), "<\"ii\"|\"i\u{130}\">");
        assert!(NameQuery::new("ii").matches("iİ"));
        assert_eq!(query("sketch"), "<\"sketch\"|\"s\u{212A}etch\">");
        // Too many spellings: the run is weakened, as before.
        assert_eq!(query("kkkkkab"), "\"ab\"");
        assert!(NameQuery::new("sketch").matches("sKetch"));
    }

    #[test]
    fn only_filters_everything_applies_exactly_allow_its_total() {
        let exact = |file: SearchFilter| {
            filter_terms_exact(&Filters {
                file,
                ..Filters::default()
            })
        };
        assert!(exact(SearchFilter::default()));
        assert!(exact(SearchFilter {
            drives: 'C'.into(),
            is_dir: Some(false),
            extensions: vec!["jpg".into()],
            ..SearchFilter::default()
        }));
        assert!(!exact(SearchFilter {
            extensions: vec!["jpg".into()],
            ..SearchFilter::default()
        }));
        assert!(!exact(SearchFilter {
            min_size: Some(1),
            ..SearchFilter::default()
        }));
        assert!(exact(SearchFilter {
            is_dir: Some(true),
            min_size: Some(1),
            ..SearchFilter::default()
        }));
        assert!(!filter_terms_exact(&Filters {
            created: (Some(1), None),
            ..Filters::default()
        }));
    }

    #[test]
    fn selected_drives_restrict_both_the_query_and_loaded_candidates() {
        let mut filters = Filters::default();
        filters.file.drives.set('D', true);
        filters.file.drives.set('E', true);
        assert_eq!(filter_terms(&filters), ["<D:|E:>"]);
        for drive in ['C', 'D', 'E'] {
            let entry = Entry {
                path: format!(r"{drive}:\Data\file.ts").into(),
                is_dir: false,
                size: Some(32),
                created: None,
                modified: None,
            };
            assert_eq!(result_item(&entry, None, &filters).is_some(), drive != 'C');
        }
    }

    #[test]
    fn a_size_filter_keeps_folders_and_unknown_sizes_as_candidates() {
        let filters = Filters {
            file: SearchFilter {
                min_size: Some(32),
                max_size: Some(64),
                ..SearchFilter::default()
            },
            ..Filters::default()
        };
        assert_eq!(
            index_query(&NameQuery::new("*"), &filters),
            "<folder:|!size:>=0|size:32..64>"
        );
    }

    #[test]
    fn creation_date_uses_the_index_without_requiring_file_access() {
        let entry = Entry {
            path: r"C:\Data\file.txt".into(),
            is_dir: false,
            size: Some(32),
            created: Some(100),
            modified: None,
        };
        let mut filters = Filters {
            created: (Some(100), Some(100)),
            ..Filters::default()
        };
        assert!(result_item(&entry, None, &filters).is_some());
        filters.created.0 = Some(101);
        assert!(result_item(&entry, None, &filters).is_none());
    }

    #[test]
    fn external_paths_must_be_absolute_and_in_the_drive_namespace() {
        assert_eq!(local_drive(r"C:\Data\file.txt"), Some('C'));
        for path in [
            r"C:relative.txt",
            r"\\host\share\file.txt",
            r"\\.\C:\file.txt",
            r"C:\Data\..\file.txt",
            r"C:\file.txt:stream",
        ] {
            assert!(local_drive(path).is_none(), "{path}");
        }
    }
}
