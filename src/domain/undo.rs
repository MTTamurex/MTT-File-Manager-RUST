//! What a finished file operation changed, kept so the user can reverse it.

use std::path::PathBuf;
use std::time::SystemTime;

/// Who asked for a file operation. Operations run to undo another one are
/// never recorded themselves, so undo cannot turn into redo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationOrigin {
    User,
    Undo,
}

/// One item that got a new name in the same folder. `identity` was read
/// under the new name, when it could be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenamedItem {
    pub from: PathBuf,
    pub to: PathBuf,
    pub identity: Option<FileIdentity>,
}

/// Which file or folder a path named: its volume and file ID. Read where the
/// operation left the item and checked again at that same path before undo
/// acts, so undo never acts on a different item that later took the path.
/// (ReFS derives the ID partly from the parent folder, so it is not compared
/// across folders.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileIdentity {
    pub volume_serial: u64,
    pub file_index: u128,
}

/// One item that a move took from `from` to `to`, where `to` did not exist
/// before the move (no merge or replacement).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MovedItem {
    pub from: PathBuf,
    pub to: PathBuf,
    /// The item at `to` right after the move.
    pub identity: FileIdentity,
}

/// A top-level item that a copy created at a path that was free.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopiedItem {
    pub path: PathBuf,
    /// The item at `path` right after the copy.
    pub identity: FileIdentity,
}

/// An item a delete sent to the Recycle Bin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecycledItem {
    pub original: PathBuf,
    /// Its `$R…` entry in the bin of the same volume.
    pub bin_entry: PathBuf,
    /// The bin entry right after the delete (the same item as the original).
    pub identity: FileIdentity,
}

/// A completed operation that can be reversed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoEntry {
    /// A single rename or every item a batch rename actually renamed.
    Rename(Vec<RenamedItem>),
    /// One move: the top-level items that can go back where they were, and
    /// how many others it changed that cannot (they merged into or replaced
    /// an existing item, or were only partly moved).
    Move {
        items: Vec<MovedItem>,
        left_behind: usize,
    },
    /// One user action. Restore the moved items before checking whether the
    /// folder created for them is still ours and empty.
    FolderWithSelection {
        path: PathBuf,
        identity: FileIdentity,
        items: Vec<MovedItem>,
        left_behind: usize,
    },
    /// One copy: the items it created, which undo sends to the Recycle Bin,
    /// and how many others it changed that undo leaves alone (they merged
    /// into or replaced an existing item).
    Copy {
        items: Vec<CopiedItem>,
        left_behind: usize,
        /// When the copy finished. Anything in a copy created or written
        /// later was changed by someone else, so undo keeps that copy.
        finished_at: SystemTime,
    },
    /// One delete to the Recycle Bin: the items undo brings back, how many
    /// other deleted items it cannot bring back, and the tags of the items and of
    /// everything inside them, which deleting cleared.
    Delete {
        items: Vec<RecycledItem>,
        left_behind: usize,
        tags: Vec<(PathBuf, Vec<i64>)>,
    },
    /// A folder the app created, removed again only while it is empty.
    NewFolder {
        path: PathBuf,
        identity: FileIdentity,
    },
}

/// The renames that give every item its previous name back, as
/// `(current path, previous name)`. Items whose previous name is not valid
/// UTF-8 cannot be expressed as a rename request and are left out.
pub fn reverse_renames(items: &[RenamedItem]) -> Vec<(PathBuf, String)> {
    items
        .iter()
        .filter_map(|item| {
            let previous_name = item.from.file_name()?.to_str()?;
            Some((item.to.clone(), previous_name.to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn renamed(from: &str, to: &str) -> RenamedItem {
        let folder = Path::new(r"C:\folder");
        RenamedItem {
            from: folder.join(from),
            to: folder.join(to),
            identity: None,
        }
    }

    #[test]
    fn reversal_renames_each_current_path_to_its_previous_name() {
        let reversed = reverse_renames(&[renamed("a.txt", "b.txt"), renamed("c.txt", "d.txt")]);
        assert_eq!(
            reversed,
            [
                (PathBuf::from(r"C:\folder\b.txt"), "a.txt".to_owned()),
                (PathBuf::from(r"C:\folder\d.txt"), "c.txt".to_owned()),
            ]
        );
    }

    #[test]
    fn reversal_of_a_swap_is_a_swap() {
        let reversed = reverse_renames(&[
            renamed("first.txt", "second.txt"),
            renamed("second.txt", "first.txt"),
        ]);
        assert_eq!(
            reversed,
            [
                (
                    PathBuf::from(r"C:\folder\second.txt"),
                    "first.txt".to_owned()
                ),
                (
                    PathBuf::from(r"C:\folder\first.txt"),
                    "second.txt".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn an_item_without_a_previous_name_is_left_out() {
        let item = RenamedItem {
            from: PathBuf::from(r"C:\"),
            to: PathBuf::from(r"C:\folder\b.txt"),
            identity: None,
        };
        assert!(reverse_renames(&[item]).is_empty());
    }
}
