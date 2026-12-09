use super::{read, DetailRow};
use crate::infrastructure::windows::ComScope;

#[test]
fn text_file_details_are_read() {
    let _com = ComScope::sta();
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, b"hello").expect("write");
    let rows = read(&file).expect("details");
    assert!(rows
        .iter()
        .any(|row| matches!(row, DetailRow::Field(field) if !field.value.is_empty())));
}
