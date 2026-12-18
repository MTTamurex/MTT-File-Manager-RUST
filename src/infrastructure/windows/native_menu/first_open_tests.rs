use crate::infrastructure::windows::com_scope::ComScope;
use crate::infrastructure::windows::shell_new::extract_background_menu;
use std::path::Path;

#[test]
#[ignore = "requires the 7-Zip Shell extension with its cascaded menu enabled and menu icons off"]
fn seven_zip_submenu_has_a_visible_icon_on_first_extraction() {
    let com = ComScope::sta();
    assert!(com.is_initialized());
    let archive = tempfile::Builder::new().suffix(".7z").tempfile().unwrap();
    let hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
    let menu = super::extract_shell_menu(hwnd, &[archive.path().to_owned()]).unwrap();
    let items = menu.items.borrow();
    let item = items
        .iter()
        .find(|item| item.text == "7-Zip")
        .expect("7-Zip submenu");
    assert!(item.pending_submenu_handle.is_some());
    let (pixels, width, height) = item.icon_rgba.as_ref().expect("7-Zip icon");
    assert_eq!(pixels.len(), (width * height * 4) as usize);
    assert!(pixels.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0));
}

#[test]
#[ignore = "requires the installed Zed Shell extension; run alone in a fresh test process"]
fn zed_is_present_on_first_background_extraction() {
    let com = ComScope::sta();
    assert!(com.is_initialized());
    let hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
    let mut found = Vec::new();
    for opening in 1..=2 {
        let menu = extract_background_menu(hwnd, Path::new(r"C:\")).unwrap();
        let items = menu.items.borrow();
        let labels: Vec<_> = items.iter().map(|item| item.text.as_str()).collect();
        eprintln!("Opening {opening}: {labels:?}");
        found.push(items.iter().any(|item| item.text == "Open with Zed"));
    }
    assert!(
        found[0],
        "Zed absent on first extraction; results: {found:?}"
    );
    assert!(found[1], "Zed absent on second extraction");
}
