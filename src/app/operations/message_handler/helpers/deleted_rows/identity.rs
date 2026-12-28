use crate::domain::file_tag::{normalize_tag_path_key, normalize_tag_path_text};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// The alias key and the spelling used to distinguish rows in both snapshots.
pub(super) fn keys<'a>(path: &'a Path, search_base: Option<&Path>) -> (PathBuf, Cow<'a, Path>) {
    let Some(base) = search_base else {
        let key = PathBuf::from(normalize_tag_path_key(path));
        return (key, Cow::Borrowed(path));
    };
    let Some(text) = path.to_str() else {
        return (path.to_owned(), Cow::Borrowed(path));
    };

    // Only the navigation base can expand a bare drive to its root. Strip
    // namespaces before splitting: even verbatim paths can arrive with `/`.
    let text = normalize_tag_path_text(text);
    let folded = PathBuf::from(text.to_lowercase());
    let Some(leaf) = folded.strip_prefix(base).ok().and_then(Path::file_name) else {
        return (path.to_owned(), Cow::Borrowed(path));
    };

    // Match the base by components, never by byte length after case folding.
    // Below it, a different parent can be the survivor of an earlier batch.
    // Preserve every directory spelling and keep the usual leaf alias policy.
    let mut parts = Path::new(&text).components();
    for _ in base.components() {
        parts.next();
    }
    let spelling = base.join(parts.as_path());
    (spelling.with_file_name(leaf), Cow::Owned(spelling))
}
