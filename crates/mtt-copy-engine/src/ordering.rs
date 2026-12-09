//! Order in which workers take small files.
use crate::plan::File;
use std::collections::HashMap;
use std::path::Path;

/// Takes one file from each destination folder in turn, so parallel workers
/// create files in different folders instead of waiting on one folder's
/// directory lock. Files keep their order within a folder; folders keep the
/// order of their first file.
pub(crate) fn spread_by_folder<'a>(files: Vec<&'a File>) -> Vec<&'a File> {
    let mut slots: HashMap<&Path, usize> = HashMap::new();
    let mut folders: Vec<std::collections::VecDeque<&'a File>> = Vec::new();
    for file in files {
        let folder = file.destination.parent().unwrap_or(Path::new(""));
        let slot = *slots.entry(folder).or_insert_with(|| {
            folders.push(Default::default());
            folders.len() - 1
        });
        folders[slot].push_back(file);
    }
    let total = folders.iter().map(|folder| folder.len()).sum();
    let mut ordered = Vec::with_capacity(total);
    while ordered.len() < total {
        for folder in &mut folders {
            if let Some(file) = folder.pop_front() {
                ordered.push(file);
            }
        }
    }
    ordered
}

#[cfg(test)]
mod tests {
    use super::spread_by_folder;
    use crate::plan::File;
    use std::path::PathBuf;

    fn file(destination: &str) -> File {
        File {
            move_source: None,
            replacement: None,
            source: PathBuf::from(destination),
            destination: PathBuf::from(destination),
            size: 1,
            modified: None,
        }
    }

    #[test]
    fn folders_take_turns_and_keep_their_own_order() {
        let files = [
            file("D:\\a\\1"),
            file("D:\\a\\2"),
            file("D:\\a\\3"),
            file("D:\\b\\1"),
            file("D:\\c\\1"),
            file("D:\\c\\2"),
        ];
        let ordered: Vec<_> = spread_by_folder(files.iter().collect())
            .into_iter()
            .map(|file| file.destination.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            ordered,
            ["D:\\a\\1", "D:\\b\\1", "D:\\c\\1", "D:\\a\\2", "D:\\c\\2", "D:\\a\\3"]
        );
    }

    #[test]
    fn empty_and_single_folder_lists_are_unchanged() {
        assert!(spread_by_folder(Vec::new()).is_empty());
        let files = [file("D:\\a\\1"), file("D:\\a\\2")];
        let ordered = spread_by_folder(files.iter().collect());
        assert_eq!(ordered.len(), 2);
        assert_eq!(ordered[0].destination, PathBuf::from("D:\\a\\1"));
    }
}
