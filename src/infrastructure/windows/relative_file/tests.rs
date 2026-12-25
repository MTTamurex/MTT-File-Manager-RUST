use super::*;
use std::fs;
use std::io::Write;

pub(crate) fn junction(link: &Path, target: &Path) -> io::Result<()> {
    let cmd = crate::infrastructure::windows::command_prompt::system_directory()?.join("cmd.exe");
    let result = std::process::Command::new(cmd)
        .args(["/d", "/c", "mklink", "/j"])
        .arg(link)
        .arg(target)
        .output()?;
    assert!(result.status.success(), "could not create test junction");
    Ok(())
}

#[test]
fn relative_names_are_always_single_components() {
    for invalid in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "a:stream",
        "a\0b",
        "C:",
        &"x".repeat(256),
    ] {
        assert!(component(invalid.as_ref()).is_err());
    }
    assert!(component("File ü.txt".as_ref()).is_ok());
}

#[test]
fn access_denied_requires_a_confirmed_collision_in_the_open_directory() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let parent = Directory::open_root(dir.path())?;
    let name = OsStr::new("file.zip");
    let error = io::Error::from_raw_os_error(ERROR_ACCESS_DENIED.0 as i32);
    assert!(!parent.rename_collision(name, &error));
    let file = parent.create(name)?;
    assert!(parent.rename_collision(name, &error));
    assert!(!parent.rename_collision(name, &io::ErrorKind::StorageFull.into()));
    drop(file);
    assert!(!parent.rename_collision(name, &error));
    Ok(())
}

#[test]
fn a_selected_junction_is_allowed_but_a_child_junction_is_rejected() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let target = dir.path().join("target");
    let outside = dir.path().join("outside");
    let selected = dir.path().join("selected");
    fs::create_dir(&target)?;
    fs::create_dir(&outside)?;
    junction(&selected, &target)?;
    junction(&target.join("link"), &outside)?;
    let root = Directory::open_root(&selected)?;
    assert!(root.child("link".as_ref()).is_err());
    assert_eq!(fs::read_dir(outside)?.count(), 0);
    let child = root.child("sub".as_ref())?;
    let out = child.create("file.txt".as_ref())?;
    out.file().write_all(b"contents")?;
    out.complete();
    assert_eq!(fs::read(target.join("sub/file.txt"))?, b"contents");
    Ok(())
}

#[test]
fn an_open_branch_and_its_partial_file_cannot_be_swapped() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let selected = dir.path().join("selected");
    let moved = dir.path().join("moved");
    fs::create_dir(&selected)?;
    let root = Directory::open_root(&selected)?;
    assert!(fs::rename(&selected, &moved).is_err());
    let parent = root.child("folder".as_ref())?;
    let child = parent.child("nested".as_ref())?;
    let out = child.create("file.txt".as_ref())?;
    for name in ["folder", "folder/nested", "folder/nested/file.txt"] {
        assert!(fs::rename(selected.join(name), &moved).is_err());
    }
    drop(out);
    assert_eq!(fs::read_dir(selected.join("folder/nested"))?.count(), 0);
    drop(child);
    drop(parent);
    fs::rename(selected.join("folder"), selected.join("other"))?;
    drop(root);
    fs::rename(selected, moved)?;
    Ok(())
}
