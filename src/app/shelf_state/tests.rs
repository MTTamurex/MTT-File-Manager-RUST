use super::*;

fn paths(names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| PathBuf::from(r"C:\folder").join(name))
        .collect()
}

fn items(names: &[&str]) -> Vec<ShelfItem> {
    paths(names)
        .into_iter()
        .map(|path| ShelfItem {
            path,
            is_dir: false,
            size: Some(1),
        })
        .collect()
}

fn shelf(names: &[&str]) -> ShelfState {
    let mut shelf = ShelfState::default();
    shelf.add(items(names));
    shelf
}

#[test]
fn adding_skips_items_already_on_the_shelf() {
    let mut shelf = shelf(&["a.txt", "b.txt"]);
    let mut added = items(&["c.txt", "c.txt"]);
    added.push(ShelfItem {
        path: PathBuf::from(r"C:\FOLDER\A.TXT"),
        is_dir: false,
        size: Some(1),
    });
    assert_eq!(shelf.add(added), 1);
    assert_eq!(shelf.targets(), paths(&["a.txt", "b.txt", "c.txt"]));
}

#[test]
fn a_move_keeps_only_items_left_at_their_source() {
    let mut shelf = shelf(&["a.txt", "b.txt", "c.txt"]);
    let (token, _) = shelf
        .begin_transfer_of(ShelfTransferKind::Move, shelf.targets())
        .unwrap();
    shelf.settle(
        token,
        ShelfSettlement::Known {
            clean: false,
            remaining: paths(&["b.txt"]),
        },
    );
    assert_eq!(shelf.targets(), paths(&["b.txt"]));
}

#[test]
fn a_clean_copy_empties_what_it_took_and_keeps_later_additions() {
    let mut shelf = shelf(&["a.txt", "b.txt"]);
    let (token, _) = shelf
        .begin_transfer_of(ShelfTransferKind::Copy, shelf.targets())
        .unwrap();
    shelf.add(items(&["late.txt"]));
    shelf.settle(
        token,
        ShelfSettlement::Known {
            clean: true,
            remaining: paths(&["a.txt", "b.txt"]),
        },
    );
    assert_eq!(shelf.targets(), paths(&["late.txt"]));
}

#[test]
fn a_copy_with_any_problem_keeps_every_item() {
    let mut shelf = shelf(&["a.txt", "b.txt"]);
    let (token, _) = shelf
        .begin_transfer_of(ShelfTransferKind::Copy, shelf.targets())
        .unwrap();
    shelf.settle(
        token,
        ShelfSettlement::Known {
            clean: false,
            remaining: paths(&["a.txt", "b.txt"]),
        },
    );
    assert_eq!(shelf.targets(), paths(&["a.txt", "b.txt"]));
}

#[test]
fn an_unknown_result_or_a_foreign_token_changes_nothing() {
    let mut shelf = shelf(&["a.txt"]);
    let (token, _) = shelf
        .begin_transfer_of(ShelfTransferKind::Move, shelf.targets())
        .unwrap();
    let empty = ShelfSettlement::Known {
        clean: true,
        remaining: Vec::new(),
    };
    shelf.settle(token + 1, empty.clone());
    shelf.settle(token, ShelfSettlement::Unknown);
    assert_eq!(shelf.targets(), paths(&["a.txt"]));
    // The token is spent: a late duplicate report is ignored.
    shelf.settle(token, empty);
    assert_eq!(shelf.targets(), paths(&["a.txt"]));
}

#[test]
fn a_drag_of_some_items_settles_only_those() {
    let mut shelf = shelf(&["a.txt", "b.txt"]);
    let (token, _) = shelf
        .begin_transfer_of(ShelfTransferKind::Move, paths(&["a.txt"]))
        .unwrap();
    shelf.settle(
        token,
        ShelfSettlement::Known {
            clean: true,
            remaining: Vec::new(),
        },
    );
    assert_eq!(shelf.targets(), paths(&["b.txt"]));
}

#[test]
fn an_empty_shelf_starts_no_transfer() {
    assert!(ShelfState::default()
        .begin_transfer_of(ShelfTransferKind::Copy, Vec::new())
        .is_none());
}
