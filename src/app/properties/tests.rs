use super::model::Request;
use super::{clamp_size, PropertiesWindows, MIN_SIZE};
use crate::infrastructure::windows::file_properties::PropertiesTarget;
use std::path::PathBuf;

fn file(name: &str) -> PropertiesTarget {
    PropertiesTarget::File(PathBuf::from(format!("C:\\{name}")))
}

#[test]
fn same_selection_focuses_the_open_window() {
    let mut windows = PropertiesWindows::default();
    windows.open(file("file.txt"));
    windows.open(file("FILE.TXT"));
    windows.open(file("other.txt"));
    let mut ids = Vec::new();
    for window in windows.windows_mut() {
        ids.push(window.id);
    }
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    let first = windows.windows_mut().next().expect("window");
    assert!(first.shared.lock().focus);
}

#[test]
fn a_renamed_item_focuses_the_window_that_renamed_it() {
    let mut windows = PropertiesWindows::default();
    windows.open(file("file.txt"));
    {
        let window = windows.windows_mut().next().expect("window");
        window.shared.lock().target = file("renamed.txt");
    }
    windows.open(file("renamed.txt"));
    assert_eq!(windows.windows_mut().count(), 1);
    windows.open(file("file.txt"));
    assert_eq!(windows.windows_mut().count(), 2);
}

#[test]
fn closed_windows_leave_with_their_size_and_requests() {
    let mut windows = PropertiesWindows::default();
    windows.open(file("file.txt"));
    {
        let window = windows.windows_mut().next().expect("window");
        let mut model = window.shared.lock();
        model
            .requests
            .push(Request::WindowsSheet(vec![PathBuf::from("C:\\file.txt")]));
        model.size = Some([500.0, 600.0]);
        model.closed = true;
    }
    let requests = windows.take_requests();
    assert_eq!(
        requests,
        vec![
            Request::WindowsSheet(vec![PathBuf::from("C:\\file.txt")]),
            Request::SaveSize([500.0, 600.0]),
        ]
    );
    assert!(windows.is_empty());
}

#[test]
fn closing_all_windows_returns_the_size_to_remember() {
    let mut windows = PropertiesWindows::default();
    windows.open(file("file.txt"));
    windows.open(file("other.txt"));
    if let Some(window) = windows.windows_mut().next() {
        window.shared.lock().size = Some([500.0, 600.0]);
    }
    assert_eq!(windows.close_all(), Some([500.0, 600.0]));
    assert!(windows.is_empty());
}

#[test]
fn size_is_kept_within_limits() {
    assert_eq!(clamp_size([10.0, f32::NAN]), MIN_SIZE);
    assert_eq!(clamp_size([600.0, 700.0]), [600.0, 700.0]);
    assert_eq!(clamp_size([9000.0, 500.0]), [4096.0, 500.0]);
}
