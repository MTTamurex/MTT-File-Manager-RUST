//! Cheap literal prefilter for Everything regex searches.
//!
//! Everything evaluates its regex against every indexed name, which is slow
//! on large indexes. Literals every match must contain let Everything discard
//! most names with a fast substring test before the regex runs.
use std::collections::BTreeSet;

use regex_syntax::hir::literal::{ExtractKind, Extractor, Literal};

// More alternatives cost Everything more than the regex they would skip.
const MAX_ALTERNATIVES: usize = 16;

/// Everything search text for the regex narrowed by its required literals
/// and `filter_terms`, or `None` to send the regex unchanged.
pub(super) fn index_query(pattern: &str, filter_terms: Vec<String>) -> Option<String> {
    // A quote would end the `regex:` argument early.
    if pattern.contains('"') {
        return None;
    }
    // Cheap terms first, so Everything rejects most names before the regex.
    let mut terms: Vec<_> = required_names(pattern).into_iter().collect();
    terms.extend(filter_terms);
    if terms.is_empty() {
        return None;
    }
    terms.push(format!("regex:\"{pattern}\""));
    Some(terms.join(" "))
}

/// Disjunction of literal runs: every name the regex matches contains all
/// runs of at least one alternative.
fn required_names(pattern: &str) -> Option<String> {
    // Patterns the Rust parser rejects (lookaround, backreferences, ...)
    // simply go to Everything without a prefilter.
    let hir = regex_syntax::Parser::new().parse(pattern).ok()?;
    // Every match starts (or ends) with one of these literals, so every
    // matching name contains one of them.
    [ExtractKind::Prefix, ExtractKind::Suffix]
        .into_iter()
        .find_map(|kind| {
            let seq = Extractor::new().kind(kind).extract(&hir);
            disjunction(seq.literals()?)
        })
}

fn disjunction(literals: &[Literal]) -> Option<String> {
    if literals.is_empty() || literals.len() > MAX_ALTERNATIVES {
        return None;
    }
    let mut branches = BTreeSet::new();
    for literal in literals {
        let runs: BTreeSet<_> = safe_runs(literal.as_bytes()).collect();
        if runs.is_empty() {
            // An unconstrained alternative makes the whole disjunction unconstrained.
            return None;
        }
        branches.insert(
            runs.iter()
                .map(|run| format!("\"{run}\""))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    let branches: Vec<_> = branches.into_iter().collect();
    Some(match branches.as_slice() {
        [single] => single.clone(),
        _ => format!(
            "<{}>",
            branches
                .iter()
                .map(|branch| if branch.contains(' ') {
                    format!("<{branch}>")
                } else {
                    branch.clone()
                })
                .collect::<Vec<_>>()
                .join("|")
        ),
    })
}

/// Lowercased runs that Everything's case-insensitive substring match finds
/// in every name the case-insensitive regex matches.
fn safe_runs(literal: &[u8]) -> impl Iterator<Item = String> + '_ {
    literal
        .split(|&byte| {
            // Non-ASCII bytes split, so runs stay valid UTF-8. `k`, `s` and
            // `i` have non-ASCII case equivalents (Kelvin sign, long s,
            // dotted/dotless I) that a regex may treat as equal.
            !(byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'(' | b')'))
                || matches!(byte.to_ascii_lowercase(), b'k' | b's' | b'i')
        })
        .filter(|run| !run.is_empty())
        .map(|run| String::from_utf8_lossy(run).to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternatives_become_a_literal_disjunction_before_the_regex() {
        assert_eq!(
            index_query(r"(19|20)\d{2}", Vec::new()).as_deref(),
            Some(r#"<"19"|"20"> regex:"(19|20)\d{2}""#)
        );
        assert_eq!(
            index_query(r"\.pdf$", Vec::new()).as_deref(),
            Some(r#"".pdf" regex:"\.pdf$""#)
        );
    }

    #[test]
    fn case_variants_collapse_and_ambiguous_letters_split_runs() {
        assert_eq!(required_names("(?i)PDF").as_deref(), Some(r#""pdf""#));
        assert_eq!(
            required_names(r"backup\.zip").as_deref(),
            Some(r#""bac" "p" "up.z""#)
        );
        assert_eq!(required_names("café").as_deref(), Some(r#""caf""#));
        assert_eq!(
            required_names("(report|draft notes)").as_deref(),
            Some(r#"<<"draft" "note">|"report">"#)
        );
    }

    #[test]
    fn filter_terms_narrow_the_regex_even_without_required_literals() {
        let terms = || vec!["D:".to_string(), "ext:jpg".to_string()];
        assert_eq!(
            index_query(r"(19|20)\d{2}", terms()).as_deref(),
            Some(r#"<"19"|"20"> D: ext:jpg regex:"(19|20)\d{2}""#)
        );
        assert_eq!(
            index_query(r"\d{4}", terms()).as_deref(),
            Some(r#"D: ext:jpg regex:"\d{4}""#)
        );
        assert_eq!(index_query(r#"say "hi""#, terms()), None);
    }

    #[test]
    fn suffix_literals_cover_patterns_with_an_open_start() {
        assert_eq!(required_names(r".*\.mkv").as_deref(), Some(r#"".m" "v""#));
        assert_eq!(required_names("[a-z]x").as_deref(), Some(r#""x""#));
    }

    #[test]
    fn unconstrained_or_unsupported_patterns_send_the_regex_unchanged() {
        for pattern in [
            r"\d{4}",
            "(?<=x)y",
            r"(a)\1",
            "foo|.",
            r"\d+x|y\d+",
            "sik",
            r#"say "hi""#,
        ] {
            assert_eq!(index_query(pattern, Vec::new()), None, "{pattern}");
        }
    }
}
