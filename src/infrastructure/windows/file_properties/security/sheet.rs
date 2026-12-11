//! Windows' own Security page, the one Explorer shows, alone in a property
//! sheet. Windows reads, edits and writes the permissions, asks for elevation
//! when needed and offers auditing and effective access. Once the page is up,
//! its Editâ€¦ or Advanced button is pressed, so that dialog opens at once.
use super::super::wide;
use std::cell::Cell;
use std::path::Path;
use windows::core::{Error, Interface, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{ERROR_NOT_SUPPORTED, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Controls::{
    PropertySheetW, HPROPSHEETPAGE, PROPSHEETHEADERW_V2, PSCB_INITIALIZED, PSH_NOCONTEXTHELP,
    PSH_PROPTITLE, PSH_USECALLBACK, PSM_GETCURRENTPAGEHWND,
};
use windows::Win32::UI::Shell::{
    BHID_DataObject, IShellExtInit, IShellItem, IShellPropSheetExt, SHCreateItemFromParsingName,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetWindowLongW, GetWindowRect, IsWindowVisible, KillTimer,
    PostMessageW, SendMessageW, SetTimer, BM_CLICK, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, BS_TYPEMASK,
    GWL_STYLE,
};

/// The Security page's own two buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetButton {
    /// "Editâ€¦": the Allow / Deny grid per account.
    Edit,
    /// "Advanced": owner, inheritance, auditing, effective access.
    Advanced,
}

/// The shell extension behind Explorer's Security tab.
const SECURITY_PAGE: GUID = GUID::from_u128(0x1f2e5c40_9550_11ce_99d2_00aa006e086c);
const PRESS_TIMER: usize = 1;
const PRESS_INTERVAL_MS: u32 = 50;
/// About two seconds for the page and its buttons to appear.
const PRESS_ATTEMPTS: u32 = 40;

thread_local! {
    /// The button to press in the sheet this thread is showing.
    static PRESS: Cell<Option<SheetButton>> = const { Cell::new(None) };
    static ATTEMPTS: Cell<u32> = const { Cell::new(0) };
}

/// Shows the sheet, owned by `owner`, and returns when it closes; what the
/// user applies is written by Windows before then. Blocks: call it on its own
/// STA thread.
pub fn show(owner: Option<HWND>, path: &Path, press: SheetButton) -> Result<(), String> {
    let message = |error: Error| error.message();
    let path_text = wide::path(path);
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let caption = wide::text(&name);
    // SAFETY: every pointer handed to Windows outlives the modal sheet.
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(path_text.as_ptr()), None).map_err(message)?;
        let data: IDataObject = item
            .BindToHandler(None, &BHID_DataObject)
            .map_err(message)?;
        let init: IShellExtInit =
            CoCreateInstance(&SECURITY_PAGE, None, CLSCTX_INPROC_SERVER).map_err(message)?;
        init.Initialize(None, &data, None).map_err(message)?;
        let extension: IShellPropSheetExt = init.cast().map_err(message)?;
        let mut pages: Vec<HPROPSHEETPAGE> = Vec::new();
        extension
            .AddPages(
                Some(add_page),
                LPARAM(std::ptr::from_mut(&mut pages) as isize),
            )
            .map_err(message)?;
        if pages.is_empty() {
            // A file system without permissions (FAT, exFAT) has no Security page.
            return Err(Error::from_hresult(HRESULT::from_win32(ERROR_NOT_SUPPORTED.0)).message());
        }
        let mut header = PROPSHEETHEADERW_V2 {
            dwSize: std::mem::size_of::<PROPSHEETHEADERW_V2>() as u32,
            // "<name> Properties", in Windows' language.
            dwFlags: PSH_PROPTITLE | PSH_NOCONTEXTHELP | PSH_USECALLBACK,
            hwndParent: owner.unwrap_or_default(),
            pszCaption: PCWSTR(caption.as_ptr()),
            nPages: pages.len() as u32,
            pfnCallback: Some(sheet_event),
            ..Default::default()
        };
        header.Anonymous3.phpage = pages.as_mut_ptr();
        PRESS.set(Some(press));
        ATTEMPTS.set(0);
        let shown = PropertySheetW(&mut header);
        PRESS.set(None);
        if shown < 0 {
            return Err(Error::from_thread().message());
        }
    }
    Ok(())
}

unsafe extern "system" fn add_page(page: HPROPSHEETPAGE, pages: LPARAM) -> BOOL {
    // SAFETY: `pages` is the Vec passed to AddPages, alive during the call.
    unsafe { (*(pages.0 as *mut Vec<HPROPSHEETPAGE>)).push(page) };
    BOOL(1)
}

unsafe extern "system" fn sheet_event(sheet: HWND, event: u32, _: LPARAM) -> i32 {
    if event == PSCB_INITIALIZED && PRESS.get().is_some() {
        // The page is created after this: look for its buttons shortly.
        // SAFETY: `sheet` is the live sheet window.
        unsafe {
            SetTimer(
                Some(sheet),
                PRESS_TIMER,
                PRESS_INTERVAL_MS,
                Some(press_button),
            )
        };
    }
    0
}

unsafe extern "system" fn press_button(sheet: HWND, _: u32, timer: usize, _: u32) {
    ATTEMPTS.set(ATTEMPTS.get() + 1);
    // SAFETY: `sheet` is the live sheet window.
    let page = unsafe { SendMessageW(sheet, PSM_GETCURRENTPAGEHWND, None, None) };
    let button = PRESS
        .get()
        .zip((page.0 != 0).then_some(HWND(page.0 as *mut _)))
        .and_then(|(press, page)| page_button(page, press));
    if button.is_none() && ATTEMPTS.get() < PRESS_ATTEMPTS {
        return;
    }
    // SAFETY: the timer and the button belong to this thread's live sheet.
    unsafe {
        let _ = KillTimer(Some(sheet), timer);
        if let Some(button) = button {
            let _ = PostMessageW(Some(button), BM_CLICK, WPARAM(0), LPARAM(0));
        }
    }
    PRESS.set(None);
}

/// The page's push buttons are Editâ€¦ above Advanced. They are told apart by
/// place, not by caption, which follows Windows' language.
fn page_button(page: HWND, press: SheetButton) -> Option<HWND> {
    let mut buttons: Vec<(i32, HWND)> = Vec::new();
    // SAFETY: the callback only runs during this call, while `buttons` lives.
    unsafe {
        let _ = EnumChildWindows(
            Some(page),
            Some(collect_push_button),
            LPARAM(std::ptr::from_mut(&mut buttons) as isize),
        );
    }
    if buttons.len() < 2 {
        return None;
    }
    buttons.sort_by_key(|(top, _)| *top);
    match press {
        SheetButton::Edit => buttons.first(),
        SheetButton::Advanced => buttons.last(),
    }
    .map(|(_, button)| *button)
}

unsafe extern "system" fn collect_push_button(window: HWND, buttons: LPARAM) -> BOOL {
    let mut class = [0u16; 16];
    // SAFETY: `window` comes from the enumeration; `buttons` is `page_button`'s Vec.
    unsafe {
        let length = GetClassNameW(window, &mut class) as usize;
        let kind = GetWindowLongW(window, GWL_STYLE) & BS_TYPEMASK;
        let mut rect = RECT::default();
        if String::from_utf16_lossy(&class[..length]).eq_ignore_ascii_case("Button")
            && (kind == BS_PUSHBUTTON || kind == BS_DEFPUSHBUTTON)
            && IsWindowVisible(window).as_bool()
            && GetWindowRect(window, &mut rect).is_ok()
        {
            (*(buttons.0 as *mut Vec<(i32, HWND)>)).push((rect.top, window));
        }
    }
    BOOL(1)
}
