//! Order in which workers take small files.
use crate::plan::File;
use std::collections::HashMap;
use std::path::Path;

/// Alternates destination folders: the first file of every folder, then the
/// second of every folder, and so on. Parallel workers then create files in
/// different folders instead of queueing on one folder's directory lock.
///
/// Each file gets a key `(its position within its folder, the folder's first
/// appearance)`; a stable sort on that key yields the alternation while files
/// keep their order within a folder and folders keep their first-seen order.
pub(crate) fn alternate_folders(files: Vec<&File>) -> Vec<&File> {
    // Folder -> (first-appearance rank, files of it seen so far).
    let mut seen: HashMap<&Path, (usize, usize)> = HashMap::new();
    let mut keyed: Vec<((usize, usize), &File)> = Vec::with_capacity(files.len());
    for file in files {
        let folder = file.destination.parent().unwrap_or(Path::new(""));
        let next_rank = seen.len();
        let (rank, count) = seen.entry(folder).or_insert((next_rank, 0));
        keyed.push(((*count, *rank), file));
        *count += 1;
    }
    keyed.sort_by_key(|(key, _)| *key);
    keyed.into_iter().map(|(_, file)| file).collect()
}

#[cfg(test)]
mod tests {
    use super::alternate_folders;
    use crate::plan::File;
    use std::path::PathBuf;

    fn file(destination: &str) -> File {
        File {
            merges: None,
            source_parent: None,
            move_source: None,
            replacement: None,
            source: PathBuf::from(destination),
            destination: PathBuf::from(destination),
            size: 1,
            modified: None,
        }
    }

    fn order(files: &[File]) -> Vec<String> {
        alternate_folders(files.iter().collect())
            .into_iter()
            .map(|file| file.destination.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn folders_alternate_and_keep_their_own_order() {
        let files = [
            file("D:\\a\\1"),
            file("D:\\a\\2"),
            file("D:\\a\\3"),
            file("D:\\b\\1"),
            file("D:\\c\\1"),
            file("D:\\c\\2"),
        ];
        assert_eq!(
            order(&files),
            ["D:\\a\\1", "D:\\b\\1", "D:\\c\\1", "D:\\a\\2", "D:\\c\\2", "D:\\a\\3"]
        );
    }

    #[test]
    fn empty_and_single_folder_lists_keep_their_order() {
        assert!(order(&[]).is_empty());
        assert_eq!(
            order(&[file("D:\\a\\2"), file("D:\\a\\1")]),
            ["D:\\a\\2", "D:\\a\\1"]
        );
    }
}
