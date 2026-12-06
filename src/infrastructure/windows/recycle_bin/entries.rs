//! The files that make up an entry in a per-account bin directory,
//! `X:\$Recycle.Bin\<account>\`: `$R…` holds the recycled item and `$I…` its
//! index record. Both share the suffix after the two-character prefix.
use std::path::{Component, Path, PathBuf, Prefix};

/// The data entry (`$R…`) a path designates, `X:\$Recycle.Bin\<account>\$R…`
/// (verbatim or not); `None` for any other shape.
pub(crate) fn data_entry(path: &str) -> Option<&Path> {
    let path = Path::new(path);
    let mut parts = path.components();
    let (
        Some(Component::Prefix(prefix)),
        Some(Component::RootDir),
        Some(Component::Normal(bin)),
        Some(Component::Normal(_)),
        Some(Component::Normal(name)),
        None,
    ) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    )
    else {
        return None;
    };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        || !bin.eq_ignore_ascii_case("$Recycle.Bin")
    {
        return None;
    }
    suffix(Path::new(name), "$R").map(|_| path)
}

/// The index record (`$I…`) of a data entry (`$R…`).
pub(crate) fn index_file(data: &Path) -> Option<PathBuf> {
    let suffix = suffix(data, "$R")?;
    Some(data.with_file_name(format!("$I{suffix}")))
}

/// The data entry (`$R…`) of an index record (`$I…`).
pub(crate) fn data_file(index: &Path) -> Option<PathBuf> {
    let suffix = suffix(index, "$I")?;
    Some(index.with_file_name(format!("$R{suffix}")))
}

/// The entry's name without its prefix: the original name is only in the
/// index record, so this is the closest readable name a data entry has.
pub(crate) fn display_name(data: &Path) -> Option<&str> {
    suffix(data, "$R")
}

fn suffix<'a>(path: &'a Path, prefix: &str) -> Option<&'a str> {
    let suffix = path.file_name()?.to_str()?.strip_prefix(prefix)?;
    (!suffix.is_empty()).then_some(suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_bin_entries_name_their_data_file() {
        for name in [
            r"C:\$Recycle.Bin\account\$RABC123.txt",
            r"\\?\d:\$RECYCLE.BIN\account\$RFOLDER",
        ] {
            assert_eq!(data_entry(name), Some(Path::new(name)));
        }
    }

    #[test]
    fn other_names_have_no_data_file() {
        for name in [
            r"C:\$Recycle.Bin\account\file.txt",
            r"C:\$Recycle.Bin\account\$R",
            r"C:\$Recycle.Bin\account\$IABC123.txt",
            r"C:\$Recycle.Bin\$RABC123.txt",
            r"C:\$Recycle.Bin\account\$RABC123\child.txt",
            r"C:\folder\account\$RABC123.txt",
            r"C:\folder\$Recycle.Bin\account\$RABC123.txt",
            r"\\server\share\$Recycle.Bin\account\$RABC123.txt",
            r"relative\$Recycle.Bin\account\$RABC123.txt",
            r"::{645FF040-5081-101B-9F08-00AA002F954E}\$RABC123.txt",
        ] {
            assert_eq!(data_entry(name), None, "{name}");
        }
    }

    #[test]
    fn data_and_index_files_pair_by_suffix() {
        let data = Path::new(r"C:\$Recycle.Bin\account\$RABC123.txt");
        let index = Path::new(r"C:\$Recycle.Bin\account\$IABC123.txt");
        assert_eq!(index_file(data).as_deref(), Some(index));
        assert_eq!(data_file(index).as_deref(), Some(data));
        assert_eq!(display_name(data), Some("ABC123.txt"));
        for other in [
            r"C:\$Recycle.Bin\account\$R",
            r"C:\$Recycle.Bin\account\file.txt",
        ] {
            assert_eq!(index_file(Path::new(other)), None);
            assert_eq!(display_name(Path::new(other)), None);
        }
        assert_eq!(data_file(data), None);
        assert_eq!(index_file(index), None);
    }
}
