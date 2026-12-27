//! Native Windows Shell context menu extraction and invocation
//! Follows .cursorrules: single responsibility, < 300 lines

use crate::infrastructure::windows::bitmap_conversion::hbitmap_to_rgba;
use std::ffi::CStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[cfg(test)]
mod first_open_tests;

#[cfg(test)]
mod drive_selection_tests;

mod cold_start;
mod drive_selection;
mod seven_zip;
pub(crate) use cold_start::extract as extract_background_context_menu;

/// Represents a single item in the shell context menu
pub struct ShellMenuItem {
    pub id: u32, // Command ID from QueryContextMenu
    pub text: String,
    pub icon_rgba: Option<(Vec<u8>, u32, u32)>,
    pub sub_items: Vec<ShellMenuItem>,
    pub is_separator: bool,
    pub is_enabled: bool,
    /// Shell command verb (e.g., "copy", "delete", "openas") for filtering
    pub command_string: Option<String>,
    /// For lazy-loaded submenus: stores the HMENU handle to load on demand
    /// This is Some() when sub_items is empty but a submenu exists
    pub pending_submenu_handle: Option<isize>,
    /// Index of this item in parent menu (for WM_INITMENUPOPUP)
    pub parent_index: u32,
}

/// Context holding the native objects alive
pub struct ShellMenuContext {
    pub items: std::cell::RefCell<Vec<ShellMenuItem>>,
    pub context_menu: IContextMenu,
    /// Keep the root menu handle alive for on-demand submenu loading
    hmenu: HMENU,
}

struct PidlCleanupGuard {
    pidls: Vec<*mut ITEMIDLIST>,
}

impl PidlCleanupGuard {
    fn new(capacity: usize) -> Self {
        Self {
            pidls: Vec::with_capacity(capacity),
        }
    }

    fn push(&mut self, pidl: *mut ITEMIDLIST) {
        self.pidls.push(pidl);
    }
}

impl Drop for PidlCleanupGuard {
    fn drop(&mut self) {
        unsafe {
            for pidl in self.pidls.drain(..) {
                CoTaskMemFree(Some(pidl as _));
            }
        }
    }
}

impl Drop for ShellMenuContext {
    fn drop(&mut self) {
        unsafe {
            // Bitmap handles exposed by shell extensions remain extension-owned.
            // The host owns only the HMENU it created.
            let _ = DestroyMenu(self.hmenu);
        }
    }
}

/// Known items that we handle internally - filter from shell menu to avoid duplicates
const KNOWN_VERBS: &[&str] = &[
    "cut",
    "copy",
    "paste",
    "delete",
    "properties",
    "rename",
    "open",
    "explore",
    "opennew",
    "opencontaining",
    "pintohome",
    "rversions",
    "copyaspath",
    "link",
    "TeraCopy.Folder",
    "newfolderwithselection",
];

/// Check if a verb should be filtered (handled by our UI)
pub fn is_known_verb(verb: &str) -> bool {
    KNOWN_VERBS.iter().any(|&v| v.eq_ignore_ascii_case(verb))
}

pub fn is_filtered_shell_text(text: &str) -> bool {
    const FILTERED_TEXT: &[&str] = &[
        "pin to quick access",
        "fixar no acesso rápido",
        "закрепить в быстром доступе",
        "restore previous versions",
        "restaurar versões anteriores",
        "восстановить предыдущие версии",
        "copy as path",
        "copiar como caminho",
        "копировать как путь",
        "create shortcut",
        "criar atalho",
        "создать ярлык",
        "always keep on this device",
        "sempre manter neste dispositivo",
        "всегда хранить на этом устройстве",
        "free up space",
        "liberar espaço",
        "освободить место",
        "open in terminal",
        "abrir no terminal",
        "открыть в терминале",
        "open in terminal (admin)",
        "abrir no terminal (admin)",
        "открыть в терминале (администратор)",
    ];
    let lower = text.to_lowercase();
    // Some extensions don't expose a verb. Match only the full action label.
    let label = lower.split('\t').next().unwrap_or_default().trim();
    matches!(
        label.trim_end_matches(['.', '…']).trim_end(),
        "new folder with selection"
            | "nova pasta com a seleção"
            | "nova pasta com seleção"
            | "criar pasta com a seleção"
            | "νέος φάκελος με την επιλογή"
            | "новая папка с выделенным"
            | "новая папка с выделенными элементами"
            | "用所选项目新建文件夹"
    ) || FILTERED_TEXT.iter().any(|entry| lower.contains(entry))
}

pub(crate) fn selection_has_single_parent(paths: &[std::path::PathBuf]) -> bool {
    // Drive roots have no filesystem parent, but share the Shell's This PC folder.
    // The resolved PIDL parents are still checked before GetUIObjectOf below.
    if !paths.is_empty() && paths.iter().all(|path| super::is_drive_root_path(path)) {
        return true;
    }
    let Some(first_parent) = paths.first().and_then(|path| path.parent()) else {
        return paths.len() == 1;
    };
    paths.iter().skip(1).all(|path| {
        path.parent().is_some_and(|parent| {
            first_parent
                .to_string_lossy()
                .eq_ignore_ascii_case(&parent.to_string_lossy())
        })
    })
}

/// Extracts native shell menu items for a path
pub fn extract_shell_menu(hwnd: HWND, paths: &[std::path::PathBuf]) -> Result<ShellMenuContext> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static CALL_COUNT: AtomicU32 = AtomicU32::new(0);
    let call_num = CALL_COUNT.fetch_add(1, Ordering::SeqCst) + 1;

    if paths.is_empty() {
        return Err(Error::from_thread());
    }
    if !selection_has_single_parent(paths) {
        return Err(Error::new(
            E_INVALIDARG,
            "Shell context menus require items from one parent folder",
        ));
    }

    if paths.len() > 1 && paths.iter().all(|path| super::is_drive_root_path(path)) {
        return drive_selection::extract(hwnd, paths);
    }

    unsafe {
        log::debug!(
            "[ShellMenu] ===== EXTRACTION #{} for: {:?} items =====",
            call_num,
            paths.len()
        );

        // Parse all paths to PIDLs and collect children
        let mut pidls_to_free = PidlCleanupGuard::new(paths.len().saturating_mul(2));
        let mut child_pidls = Vec::with_capacity(paths.len());
        let mut parent_folder_opt: Option<IShellFolder> = None;
        let mut expected_parent_pidl: Option<*mut ITEMIDLIST> = None;

        for path in paths {
            let wide_path: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            SHParseDisplayName(PCWSTR(wide_path.as_ptr()), None, &mut pidl, 0, None)?;
            if pidl.is_null() {
                return Err(Error::new(
                    E_INVALIDARG,
                    "Shell returned a null item ID list",
                ));
            }
            pidls_to_free.push(pidl);

            let parent_pidl = ILClone(pidl);
            if parent_pidl.is_null() {
                return Err(Error::new(
                    E_OUTOFMEMORY,
                    "Failed to clone the Shell parent item ID list",
                ));
            }
            pidls_to_free.push(parent_pidl);
            if !ILRemoveLastID(Some(parent_pidl)).as_bool() {
                return Err(Error::new(
                    E_INVALIDARG,
                    "Shell item does not have a resolvable parent",
                ));
            }
            if let Some(expected) = expected_parent_pidl {
                if !ILIsEqual(expected, parent_pidl).as_bool() {
                    return Err(Error::new(
                        E_INVALIDARG,
                        "Shell context menu items resolved to different parent folders",
                    ));
                }
            } else {
                expected_parent_pidl = Some(parent_pidl);
            }

            let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
            let folder = SHBindToParent(pidl, Some(&mut child))?;
            if child.is_null() {
                return Err(Error::new(E_INVALIDARG, "Shell returned a null child item"));
            }
            if parent_folder_opt.is_none() {
                parent_folder_opt = Some(folder);
            }
            child_pidls.push(child as *const ITEMIDLIST);
        }

        if child_pidls.len() != paths.len() {
            return Err(Error::new(
                E_INVALIDARG,
                "Shell context menu selection was only partially resolved",
            ));
        }

        let Some(parent_folder) = parent_folder_opt else {
            return Err(Error::from_thread());
        };

        // Get IContextMenu
        let context_menu: IContextMenu = parent_folder.GetUIObjectOf(hwnd, &child_pidls, None)?;

        extract_context_menu(context_menu)
    }
}

/// Queries an already initialized Shell context-menu object and keeps all native
/// resources alive for lazy submenu loading and command invocation.
pub(crate) fn extract_context_menu(context_menu: IContextMenu) -> Result<ShellMenuContext> {
    unsafe {
        let hmenu = CreatePopupMenu()?;
        let query_started = std::time::Instant::now();
        if let Err(e) = context_menu
            .QueryContextMenu(hmenu, 0, 1, 0x7FFF, CMF_NORMAL | CMF_SYNCCASCADEMENU)
            .ok()
        {
            let _ = DestroyMenu(hmenu);
            return Err(e);
        }
        let query_elapsed = query_started.elapsed();

        // We render a snapshot rather than calling TrackPopupMenu. Deliver the
        // root popup initialization before reading it so handlers can materialize
        // commands on the first opening, just as they do for a native popup.
        if let Ok(ctx2) = context_menu.cast::<IContextMenu2>() {
            let _ = ctx2.HandleMenuMsg(WM_INITMENUPOPUP, WPARAM(hmenu.0 as usize), LPARAM(0));
        }

        let count = GetMenuItemCount(Some(hmenu));
        log::debug!("[ShellMenu] Total menu items: {}", count);

        let materialize_started = std::time::Instant::now();
        let mut items = Vec::new();
        let mut pending_count = 0;
        for i in 0..count {
            if let Some(item) = extract_item_info(&context_menu, hmenu, i as u32, false) {
                if item.pending_submenu_handle.is_some() {
                    pending_count += 1;
                    log::trace!("[ShellMenu] Item '{}' has PENDING submenu", item.text);
                } else if !item.sub_items.is_empty() {
                    log::trace!(
                        "[ShellMenu] Item '{}' has {} sub-items",
                        item.text,
                        item.sub_items.len()
                    );
                }
                items.push(item);
            }
        }
        log::debug!(
            "[ShellMenu] Extracted {} items, {} with pending submenus",
            items.len(),
            pending_count
        );

        let materialize_elapsed = materialize_started.elapsed();
        log::debug!(
            "[ShellMenu] Query {:.1}ms, materialize {:.1}ms",
            query_elapsed.as_secs_f64() * 1000.0,
            materialize_elapsed.as_secs_f64() * 1000.0,
        );

        Ok(ShellMenuContext {
            items: std::cell::RefCell::new(items),
            context_menu,
            hmenu,
        })
    }
}

/// Get command string (verb) for a menu item
unsafe fn get_command_string(context_menu: &IContextMenu, cmd_id: u32) -> Option<String> {
    // Avoid AccessViolationException on some items (NVIDIA, etc.)
    if cmd_id > 5000 {
        return None;
    }

    let mut buffer = [0u8; 256];
    let result = context_menu.GetCommandString(
        (cmd_id - 1) as usize, // Offset by -1 as per QueryContextMenu
        GCS_VERBA,
        None,
        PSTR(buffer.as_mut_ptr()),
        buffer.len() as u32,
    );

    if result.is_ok() {
        if let Ok(cstr) = CStr::from_bytes_until_nul(&buffer) {
            if let Ok(s) = cstr.to_str() {
                if !s.is_empty() {
                    return Some(s.to_string());
                }
            }
        }
    }
    None
}

unsafe fn extract_item_info(
    context_menu: &IContextMenu,
    hmenu: HMENU,
    index: u32,
    recursive: bool,
) -> Option<ShellMenuItem> {
    let mut info = MENUITEMINFOW {
        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE
            | MIIM_ID
            | MIIM_STATE
            | MIIM_BITMAP
            | MIIM_CHECKMARKS
            | MIIM_DATA
            | MIIM_SUBMENU
            | MIIM_STRING,
        dwTypeData: PWSTR::default(),
        cch: 0,
        ..Default::default()
    };

    // First call to get string length
    if GetMenuItemInfoW(hmenu, index, true, &mut info).is_err() {
        return None;
    }

    let is_separator = (info.fType & MFT_SEPARATOR) != MENU_ITEM_TYPE(0);
    let is_enabled = (info.fState & MFS_DISABLED) == MENU_ITEM_STATE(0);

    let mut text = String::new();
    if !is_separator && info.cch > 0 {
        let mut buffer = vec![0u16; info.cch as usize + 1];
        info.dwTypeData = PWSTR(buffer.as_mut_ptr());
        info.cch += 1;
        let _ = GetMenuItemInfoW(hmenu, index, true, &mut info);
        text = String::from_utf16_lossy(&buffer)
            .trim_matches('\0')
            .replace('&', ""); // Remove keyboard mnemonics for egui
    }

    // Get command string (verb) for filtering
    let command_string = if !is_separator && info.wID >= 1 {
        get_command_string(context_menu, info.wID)
    } else {
        None
    };

    let skip_icon =
        command_string.as_deref().is_some_and(is_known_verb) || is_filtered_shell_text(&text);
    let icon_rgba = if skip_icon {
        None
    } else if !info.hbmpItem.0.is_null() && !std::ptr::eq(info.hbmpItem.0, HBMMENU_CALLBACK.0) {
        match hbitmap_to_rgba(info.hbmpItem) {
            Ok(icon) => Some(icon),
            Err(error) => {
                log::debug!(
                    "[ShellMenu] Icon conversion failed for '{}' (index {index}): {error}",
                    text
                );
                None
            }
        }
    } else if !info.hbmpUnchecked.0.is_null() {
        // Legacy extensions (FastCopy, IDrive, Malwarebytes) publish their icon
        // as the unchecked check-mark bitmap; Explorer renders it as the item
        // icon when hbmpItem is absent, so mirror that here.
        match hbitmap_to_rgba(info.hbmpUnchecked) {
            Ok(icon) => Some(icon),
            Err(error) => {
                log::debug!(
                    "[ShellMenu] Unchecked-bitmap icon conversion failed for '{}' (index {index}): {error}",
                    text
                );
                None
            }
        }
    } else if !info.hbmpChecked.0.is_null() {
        match hbitmap_to_rgba(info.hbmpChecked) {
            Ok(icon) => Some(icon),
            Err(error) => {
                log::debug!(
                    "[ShellMenu] Checked-bitmap icon conversion failed for '{}' (index {index}): {error}",
                    text
                );
                None
            }
        }
    } else if !info.hSubMenu.0.is_null()
        && seven_zip::is_main_menu(command_string.as_deref(), &text)
    {
        seven_zip::icon()
    } else {
        if !is_separator {
            log::debug!(
                "[ShellMenu] Item '{}' (index {index}) has no icon source",
                text
            );
        }
        None
    };

    let mut sub_items = Vec::new();
    let mut pending_submenu_handle = None;

    if !info.hSubMenu.0.is_null() {
        if recursive {
            // Send WM_INITMENUPOPUP BEFORE checking item count to trigger lazy loading
            if let Ok(ctx2) = context_menu.cast::<IContextMenu2>() {
                let _ = ctx2
                    .HandleMenuMsg(
                        WM_INITMENUPOPUP,
                        WPARAM(info.hSubMenu.0 as usize),
                        LPARAM(index as isize),
                    )
                    .ok();
            }

            let sub_count = GetMenuItemCount(Some(info.hSubMenu));
            if sub_count > 0 {
                // Submenu has items - extract them recursively (only if permitted)
                for i in 0..sub_count {
                    if let Some(sub_item) =
                        extract_item_info(context_menu, info.hSubMenu, i as u32, true)
                    {
                        sub_items.push(sub_item);
                    }
                }
            } else {
                pending_submenu_handle = Some(info.hSubMenu.0 as isize);
            }
        } else {
            // Lazy mode: Store handle for on-demand loading
            pending_submenu_handle = Some(info.hSubMenu.0 as isize);
        }
    }

    Some(ShellMenuItem {
        id: info.wID,
        text,
        icon_rgba,
        sub_items,
        is_separator,
        is_enabled,
        command_string,
        pending_submenu_handle,
        parent_index: index,
    })
}

impl ShellMenuContext {
    /// Load a pending submenu on demand (called when user hovers over the submenu in UI)
    /// This sends WM_INITMENUPOPUP to trigger lazy loading and extracts the items
    pub fn load_pending_submenu(&self, item: &mut ShellMenuItem) -> bool {
        if let Some(hmenu_ptr) = item.pending_submenu_handle.take() {
            unsafe {
                let hsubmenu = HMENU(hmenu_ptr as *mut _);

                // Send WM_INITMENUPOPUP to trigger lazy loading
                if let Ok(ctx2) = self.context_menu.cast::<IContextMenu2>() {
                    let _ = ctx2
                        .HandleMenuMsg(
                            WM_INITMENUPOPUP,
                            WPARAM(hmenu_ptr as usize),
                            LPARAM(item.parent_index as isize),
                        )
                        .ok();
                }

                // Now extract the items
                let sub_count = GetMenuItemCount(Some(hsubmenu));
                for i in 0..sub_count {
                    if let Some(sub_item) =
                        extract_item_info(&self.context_menu, hsubmenu, i as u32, false)
                    {
                        item.sub_items.push(sub_item);
                    }
                }

                return !item.sub_items.is_empty();
            }
        }
        false
    }

    /// Check if an item has a pending submenu that needs loading
    pub fn has_pending_submenu(item: &ShellMenuItem) -> bool {
        item.pending_submenu_handle.is_some()
    }
}

pub fn invoke_menu_command(
    hwnd: HWND,
    context_menu: &IContextMenu,
    command_id: u32,
    screen_x: i32,
    screen_y: i32,
    working_directory: Option<&std::path::Path>,
) -> Result<()> {
    unsafe {
        // QueryContextMenu() was called with idCmdFirst = 1.
        // InvokeCommand expects a zero-based offset encoded as MAKEINTRESOURCE.
        let command_offset = command_id.saturating_sub(1) as usize;

        // Use the real cursor position when available (screen coordinates),
        // because egui menu coordinates are not guaranteed to be absolute screen coords.
        let mut invoke_point = POINT {
            x: screen_x,
            y: screen_y,
        };
        let has_cursor_point = GetCursorPos(&mut invoke_point).is_ok();

        // Unicode + async improve compatibility with modern shell extensions (including cloud providers).
        let mut invoke_mask = SEE_MASK_UNICODE | SEE_MASK_ASYNCOK;
        if has_cursor_point {
            invoke_mask |= CMIC_MASK_PTINVOKE;
        }

        // Explorer passes the folder as `lpDirectory` when it invokes a
        // folder-background command. Static verbs whose command template uses
        // `%V` (e.g. "Open with Zed" under `Directory\Background\shell`) rely
        // on that member; without it some Windows versions fail the launch
        // with "no application associated with the specified file".
        let working_dir_wide: Option<Vec<u16>> = working_directory.map(|dir| {
            dir.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        });
        // CMIC_MASK_UNICODE asks handlers to prefer the Unicode members, but
        // legacy handlers may still read the ANSI ones — fill them only when
        // the path is representable without loss.
        let working_dir_ansi: Option<Vec<u8>> = working_directory
            .and_then(|dir| dir.as_os_str().to_str())
            .filter(|dir| dir.is_ascii())
            .map(|dir| {
                let mut bytes = dir.as_bytes().to_vec();
                bytes.push(0);
                bytes
            });

        let invoke = CMINVOKECOMMANDINFOEX {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: invoke_mask,
            hwnd,
            lpVerb: PCSTR(command_offset as *const u8),
            lpVerbW: PCWSTR(command_offset as *const u16),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: invoke_point,
            lpDirectory: working_dir_ansi
                .as_ref()
                .map_or(PCSTR::null(), |bytes| PCSTR(bytes.as_ptr())),
            lpDirectoryW: working_dir_wide
                .as_ref()
                .map_or(PCWSTR::null(), |wide| PCWSTR(wide.as_ptr())),
            ..Default::default()
        };

        let result = context_menu.InvokeCommand(std::ptr::addr_of!(invoke) as *const _);
        if let Err(ref error) = result {
            log::warn!(
                "[ShellMenu] InvokeCommand failed for command {} (working directory: {:?}): {}",
                command_id,
                working_directory,
                error
            );
        }
        result
    }
}

pub fn show_properties_dialog(hwnd: HWND, path: &std::path::Path) -> Result<()> {
    use windows::Win32::UI::Shell::{SHObjectProperties, SHOP_FILEPATH};

    let path_str = path.to_string_lossy();
    let wide_path: Vec<u16> = path_str.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        // SAFETY: wide_path is null-terminated, SHOP_FILEPATH specifies we are passing a path string
        SHObjectProperties(Some(hwnd), SHOP_FILEPATH, PCWSTR(wide_path.as_ptr()), None).ok()
    }
}

fn find_properties_command(items: &[ShellMenuItem]) -> Option<u32> {
    items.iter().find_map(|item| {
        if item
            .command_string
            .as_deref()
            .is_some_and(|verb| verb.eq_ignore_ascii_case("properties"))
        {
            Some(item.id)
        } else {
            find_properties_command(&item.sub_items)
        }
    })
}

/// Prefer the Shell's multi-select Properties command for items in one folder.
/// If the Shell cannot expose that command, fall back to one dialog per path.
pub fn show_properties_dialogs(hwnd: HWND, paths: &[std::path::PathBuf]) -> Result<()> {
    if paths.len() > 1 && selection_has_single_parent(paths) {
        if let Ok(context) = extract_shell_menu(hwnd, paths) {
            let command = find_properties_command(&context.items.borrow());
            if let Some(command) = command {
                if invoke_menu_command(hwnd, &context.context_menu, command, 0, 0, None).is_ok() {
                    return Ok(());
                }
            }
        }
    }

    let mut first_error = None;
    for path in paths {
        if let Err(error) = show_properties_dialog(hwnd, path) {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::{
        find_properties_command, is_filtered_shell_text, is_known_verb,
        selection_has_single_parent, ShellMenuItem,
    };
    use std::path::PathBuf;

    #[test]
    fn folder_with_selection_replaces_only_the_equivalent_shell_action() {
        assert!(is_known_verb("TeraCopy.Folder"));
        assert!(is_known_verb("newFolderWithSelection"));
        assert!(is_filtered_shell_text("New folder with selection…\tCtrl+F"));
        assert!(is_filtered_shell_text("Nova pasta com a seleção"));
        for verb in ["newfolder", "TeraCopy.Copy", "TeraCopy.Move"] {
            assert!(!is_known_verb(verb));
        }
        assert!(!is_filtered_shell_text("New folder"));
        assert!(!is_filtered_shell_text(
            "New folder with selection and open"
        ));
    }

    #[test]
    fn shell_selection_requires_one_parent_folder() {
        assert!(selection_has_single_parent(&[
            PathBuf::from(r"C:\Folder\a.txt"),
            PathBuf::from(r"c:\folder\b.txt"),
        ]));
        assert!(!selection_has_single_parent(&[
            PathBuf::from(r"C:\Folder\a.txt"),
            PathBuf::from(r"C:\Other\b.txt"),
        ]));
    }

    #[test]
    fn shell_selection_accepts_multiple_drive_roots() {
        assert!(selection_has_single_parent(&[
            PathBuf::from(r"C:\"),
            PathBuf::from(r"D:\"),
            PathBuf::from(r"Z:\"),
        ]));
    }

    #[test]
    fn shell_selection_rejects_drive_roots_mixed_with_other_items() {
        for paths in [
            [PathBuf::from(r"C:\"), PathBuf::from(r"D:\Folder")],
            [PathBuf::from(r"D:\Folder"), PathBuf::from(r"C:\")],
            [PathBuf::from(r"C:\Folder"), PathBuf::from(r"D:\Folder")],
        ] {
            assert!(!selection_has_single_parent(&paths));
        }
    }

    #[test]
    fn properties_verb_is_found_in_nested_shell_menu_items() {
        let item = ShellMenuItem {
            id: 17,
            text: "Properties".to_owned(),
            icon_rgba: None,
            sub_items: Vec::new(),
            is_separator: false,
            is_enabled: true,
            command_string: Some("PROPERTIES".to_owned()),
            pending_submenu_handle: None,
            parent_index: 0,
        };
        let parent = ShellMenuItem {
            id: 3,
            text: "More".to_owned(),
            icon_rgba: None,
            sub_items: vec![item],
            is_separator: false,
            is_enabled: true,
            command_string: None,
            pending_submenu_handle: None,
            parent_index: 0,
        };
        assert_eq!(find_properties_command(&[parent]), Some(17));
    }
}
