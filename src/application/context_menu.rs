//! Context menu state management
//! Follows .cursorrules: single responsibility, < 300 lines

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui;

mod folder_targets;

pub const EXTRACT_ALL_PENDING_ID: i32 = -203;
pub const EXTRACT_ALL_PENDING_COMMAND: &str = "extract_all_pending";
pub const EXTRACT_ALL_ID: i32 = -204;
pub const OPEN_IN_MTT_ID: i32 = -87;

/// Identifies Windows' generic application-association command, rather than a
/// third-party command whose label starts with "Open with".
pub fn is_generic_open_with_command(command: Option<&str>, text: &str) -> bool {
    if let Some(command) = command {
        return command.eq_ignore_ascii_case("openas") || command == "open_with_shell_fallback";
    }

    let text = text
        .trim()
        .trim_end_matches(['.', '\u{2026}'])
        .trim()
        .to_lowercase();
    matches!(
        text.as_str(),
        "open with" | "abrir com" | "打开方式" | "открыть с помощью"
    )
}

/// A single item in the context menu (matches Files ContextMenuFlyoutItemViewModel)
#[derive(Clone)]
pub struct ContextMenuItem {
    /// Unique ID for shell commands (positive) or internal commands (negative)
    pub id: i32,
    /// Display text (mnemonics like & already removed)
    pub text: String,
    /// Full label for assistive technology and when the Windows elevation shield is unavailable.
    pub elevation_label: Option<String>,
    /// 16x16 icon texture
    pub icon: Option<egui::TextureHandle>,
    /// Submenu items (for expandable menus like 7-Zip, WinRAR)
    pub sub_items: Vec<ContextMenuItem>,
    /// True if this is a separator line
    pub is_separator: bool,
    /// Whether the item is clickable
    pub is_enabled: bool,
    /// Primary items appear in the header bar (Cut, Copy, Paste, Delete, Rename, Properties)
    pub is_primary: bool,
    /// Keyboard shortcut display (e.g., "Ctrl+C", "Alt+Ctrl+Enter")
    pub keyboard_shortcut: Option<String>,
    /// Shell command verb (e.g., "copy", "delete", "openas") for filtering
    pub command_string: Option<String>,
    /// Items that should go in "Show more options" overflow menu
    pub show_in_overflow: bool,
    /// True if this item has a pending submenu that needs on-demand loading
    pub has_pending_submenu: bool,
    /// SVG icon name for secondary menu items (e.g., "cut", "copy", "delete")
    pub svg_icon_name: Option<String>,
    /// True if this is a non-interactive placeholder shown while shell items are loading
    pub is_loading_placeholder: bool,
    /// Checked state for app-defined submenu items.
    pub is_checked: bool,
    /// Optional leading color for app-defined tag items.
    pub leading_color: Option<egui::Color32>,
    /// When true, clicking a submenu parent row fires its own command
    /// (used by the tag tree: the parent row toggles the tag while hover
    /// opens its sub-tags). Shell submenu parents keep the default `false`.
    pub fire_command_on_click: bool,
}

impl Default for ContextMenuItem {
    fn default() -> Self {
        Self {
            id: 0,
            text: String::new(),
            elevation_label: None,
            icon: None,
            sub_items: Vec::new(),
            is_separator: false,
            is_enabled: true,
            is_primary: false,
            keyboard_shortcut: None,
            command_string: None,
            show_in_overflow: false,
            has_pending_submenu: false,
            svg_icon_name: None,
            is_loading_placeholder: false,
            is_checked: false,
            leading_color: None,
            fire_command_on_click: false,
        }
    }
}

impl ContextMenuItem {
    /// Creates a new regular menu item
    pub fn new(id: i32, text: impl Into<String>) -> Self {
        Self {
            id,
            text: text.into(),
            is_enabled: true,
            ..Default::default()
        }
    }

    /// Creates a separator
    pub fn separator() -> Self {
        Self {
            is_separator: true,
            ..Default::default()
        }
    }

    /// Creates a primary item (appears in header bar)
    pub fn primary(id: i32, text: impl Into<String>) -> Self {
        Self {
            id,
            text: text.into(),
            is_primary: true,
            is_enabled: true,
            ..Default::default()
        }
    }

    /// Mark an elevated action with the Windows shield after its regular label.
    pub fn with_elevation_label(mut self, label: impl Into<String>) -> Self {
        self.elevation_label = Some(label.into());
        self
    }

    /// Builder: add keyboard shortcut
    pub fn with_shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.keyboard_shortcut = Some(shortcut.into());
        self
    }

    /// Builder: add icon
    pub fn with_icon(mut self, icon: egui::TextureHandle) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Builder: set command string (shell verb)
    pub fn with_command(mut self, cmd: impl Into<String>) -> Self {
        self.command_string = Some(cmd.into());
        self
    }

    /// Builder: mark as overflow item
    pub fn in_overflow(mut self) -> Self {
        self.show_in_overflow = true;
        self
    }

    /// Builder: set enabled state
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.is_enabled = enabled;
        self
    }

    /// Builder: add sub-items
    pub fn with_subitems(mut self, items: Vec<ContextMenuItem>) -> Self {
        self.sub_items = items;
        self
    }

    /// Builder: add SVG icon name for secondary menu items
    pub fn with_svg_icon(mut self, name: impl Into<String>) -> Self {
        self.svg_icon_name = Some(name.into());
        self
    }

    /// Builder: set checked state.
    pub fn checked(mut self, checked: bool) -> Self {
        self.is_checked = checked;
        self
    }

    /// Builder: add a leading tag color.
    pub fn with_leading_color(mut self, color: egui::Color32) -> Self {
        self.leading_color = Some(color);
        self
    }

    /// Builder: clicking the submenu parent row fires its own command
    /// instead of only opening the submenu (hover still opens it).
    pub fn with_command_on_click(mut self) -> Self {
        self.fire_command_on_click = true;
        self
    }
}

impl std::fmt::Debug for ContextMenuItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextMenuItem")
            .field("id", &self.id)
            .field("text", &self.text)
            .field("sub_items_count", &self.sub_items.len())
            .field("is_separator", &self.is_separator)
            .field("is_enabled", &self.is_enabled)
            .field("is_primary", &self.is_primary)
            .field("svg_icon_name", &self.svg_icon_name)
            .finish()
    }
}

/// Context menu state
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ContextMenuOrigin {
    #[default]
    FileView,
    GlobalSearch,
    SidebarTree,
}

impl ContextMenuOrigin {
    pub fn allows_paste(self) -> bool {
        self != Self::GlobalSearch
    }

    pub fn uses_file_view_location(self) -> bool {
        self == Self::FileView
    }
}

#[derive(Clone)]
pub struct ContextMenuState {
    pub is_open: bool,
    pub position: egui::Pos2,
    pub item_index: Option<usize>,
    pub target_paths: Vec<PathBuf>,
    /// Directory classification captured from the source listing, without UI-thread I/O.
    pub folder_targets: Vec<PathBuf>,
    pub operation_directory: Option<PathBuf>,
    pub is_empty_area: bool,
    pub origin: ContextMenuOrigin,
    pub primary_is_directory: Option<bool>,
    pub origin_panel_is_left: Option<bool>,
    pub sidebar_folder_target: Option<super::sidebar_tree::SidebarFolderTarget>,

    /// Dynamic items extracted from Shell or built for empty area
    pub items: Vec<ContextMenuItem>,

    // M-5: Pre-partitioned indices into `items` — computed once on assignment,
    // not rebuilt every frame. Set `partition_dirty = true` whenever items change.
    pub partition_dirty: bool,
    pub primary_indices: Vec<usize>,
    pub secondary_indices: Vec<usize>,
    pub overflow_indices: Vec<usize>,

    /// The ID of the command selected by the user (positive for Shell, negative for internal)
    pub selected_command_id: Option<i32>,
    /// Start of an early Extract All click waiting for the Shell command ID.
    pub extract_all_pending_since: Option<std::time::Instant>,

    /// Native shell context (holds IContextMenu and other COM objects alive)
    /// Stored as Any to keep the application layer agnostic of Win32 types
    /// Note: Not thread-safe - must only be accessed from main thread
    pub native_context: Option<std::rc::Rc<dyn std::any::Any>>,

    /// ID of an item whose submenu needs lazy loading
    pub pending_load_item: Option<i32>,
    /// Submenus already dispatched to the Shell worker.
    pub loading_submenu_ids: HashSet<i32>,
    /// Signals that a newly opened menu must discard hover state from the prior session.
    submenu_reset_pending: bool,
}

impl Default for ContextMenuState {
    fn default() -> Self {
        Self {
            is_open: false,
            position: egui::Pos2::ZERO,
            item_index: None,
            target_paths: Vec::new(),
            folder_targets: Vec::new(),
            operation_directory: None,
            is_empty_area: false,
            origin: ContextMenuOrigin::FileView,
            primary_is_directory: None,
            origin_panel_is_left: None,
            sidebar_folder_target: None,
            items: Vec::new(),
            partition_dirty: true,
            primary_indices: Vec::new(),
            secondary_indices: Vec::new(),
            overflow_indices: Vec::new(),
            selected_command_id: None,
            extract_all_pending_since: None,
            native_context: None,
            pending_load_item: None,
            loading_submenu_ids: HashSet::new(),
            submenu_reset_pending: false,
        }
    }
}

impl ContextMenuState {
    /// Creates a new context menu state
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the context menu at the specified position
    pub fn open(
        &mut self,
        position: egui::Pos2,
        item_index: Option<usize>,
        target_paths: Vec<PathBuf>,
        is_empty_area: bool,
    ) {
        self.is_open = true;
        self.submenu_reset_pending = true;
        self.position = position;
        self.item_index = item_index;
        self.target_paths = target_paths;
        self.folder_targets.clear();
        self.operation_directory = is_empty_area
            .then(|| self.target_paths.first().cloned())
            .flatten();
        self.is_empty_area = is_empty_area;
        self.selected_command_id = None;
        self.extract_all_pending_since = None;
        self.native_context = None;
        self.pending_load_item = None;
        self.loading_submenu_ids.clear();
        self.origin = ContextMenuOrigin::FileView;
        self.primary_is_directory = is_empty_area.then_some(true);
        self.origin_panel_is_left = None;
        self.sidebar_folder_target = None;
    }

    pub fn open_for_sidebar_tree(&mut self, position: egui::Pos2, path: PathBuf) {
        let directory = path.parent().unwrap_or(&path).to_path_buf();
        self.open(position, None, vec![path], false);
        self.origin = ContextMenuOrigin::SidebarTree;
        self.primary_is_directory = Some(true);
        self.operation_directory = Some(directory);
    }

    pub fn open_for_global_search(
        &mut self,
        position: egui::Pos2,
        target_paths: Vec<PathBuf>,
        primary_is_directory: bool,
    ) {
        self.is_open = true;
        self.submenu_reset_pending = true;
        self.position = position;
        self.item_index = None;
        self.target_paths = target_paths;
        self.folder_targets.clear();
        self.operation_directory = None;
        self.is_empty_area = false;
        self.selected_command_id = None;
        self.extract_all_pending_since = None;
        self.native_context = None;
        self.pending_load_item = None;
        self.loading_submenu_ids.clear();
        self.origin = ContextMenuOrigin::GlobalSearch;
        self.primary_is_directory = Some(primary_is_directory);
        self.origin_panel_is_left = None;
        self.sidebar_folder_target = None;
    }

    /// Closes the context menu
    pub fn close(&mut self) {
        self.is_open = false;
        self.item_index = None;
        self.target_paths.clear();
        self.folder_targets.clear();
        self.operation_directory = None;
        self.is_empty_area = false;
        self.origin = ContextMenuOrigin::FileView;
        self.primary_is_directory = None;
        self.origin_panel_is_left = None;
        self.sidebar_folder_target = None;
        self.items.clear();
        self.partition_dirty = true;
        self.primary_indices.clear();
        self.secondary_indices.clear();
        self.overflow_indices.clear();
        self.selected_command_id = None;
        self.extract_all_pending_since = None;
        self.native_context = None;
        self.pending_load_item = None;
        self.loading_submenu_ids.clear();
        self.submenu_reset_pending = false;
    }

    /// Recompute primary/secondary/overflow index partitions.
    /// Call after any mutation to `items`.
    pub fn partition_items(&mut self) {
        self.primary_indices.clear();
        self.secondary_indices.clear();
        self.overflow_indices.clear();
        for (i, item) in self.items.iter().enumerate() {
            if item.is_primary && !item.is_separator {
                self.primary_indices.push(i);
            } else if item.show_in_overflow {
                self.overflow_indices.push(i);
            } else {
                self.secondary_indices.push(i);
            }
        }
        self.partition_dirty = false;
    }

    /// Checks if the context menu is open for a specific item
    pub fn is_open_for_item(&self, index: usize) -> bool {
        self.is_open && self.item_index == Some(index)
    }

    /// Checks if the context menu is open for empty area
    pub fn is_open_for_empty_area(&self) -> bool {
        self.is_open && self.is_empty_area
    }

    pub fn begin_submenu_load(&mut self, item_id: i32) -> bool {
        self.loading_submenu_ids.insert(item_id)
    }

    pub fn finish_submenu_load(&mut self, item_id: i32) {
        self.loading_submenu_ids.remove(&item_id);
    }

    pub(crate) fn take_submenu_reset_request(&mut self) -> bool {
        std::mem::take(&mut self.submenu_reset_pending)
    }
}

impl std::fmt::Debug for ContextMenuState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextMenuState")
            .field("is_open", &self.is_open)
            .field("position", &self.position)
            .field("item_index", &self.item_index)
            .field("target_paths", &self.target_paths)
            .field("operation_directory", &self.operation_directory)
            .field("is_empty_area", &self.is_empty_area)
            .field("origin_panel_is_left", &self.origin_panel_is_left)
            .field("items_count", &self.items.len())
            .field("selected_command_id", &self.selected_command_id)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::{is_generic_open_with_command, ContextMenuOrigin, ContextMenuState};

    #[test]
    fn global_search_context_menu_never_offers_paste() {
        assert!(ContextMenuOrigin::FileView.allows_paste());
        assert!(!ContextMenuOrigin::GlobalSearch.allows_paste());
    }

    #[test]
    fn sidebar_node_identity_is_cleared_when_a_menu_is_closed_or_replaced() {
        let target = crate::application::sidebar_tree::SidebarFolderTarget::new(
            eframe::egui::Id::new("cloud_tree"),
            std::path::Path::new(r"C:\Folder"),
            "Folder",
        );
        for replacement in 0..3 {
            let mut menu = ContextMenuState::default();
            menu.open_for_sidebar_tree(eframe::egui::Pos2::ZERO, target.path.clone());
            menu.sidebar_folder_target = Some(target.clone());
            match replacement {
                0 => menu.close(),
                1 => menu.open(eframe::egui::Pos2::ZERO, None, Vec::new(), true),
                _ => menu.open_for_global_search(eframe::egui::Pos2::ZERO, Vec::new(), false),
            }
            assert!(menu.sidebar_folder_target.is_none());
        }
    }

    #[test]
    fn sidebar_tree_menu_replaces_prior_targets_and_does_not_inherit_the_file_view_location() {
        let mut menu = ContextMenuState::default();
        menu.open_for_global_search(
            eframe::egui::Pos2::ZERO,
            vec![r"C:\Other\file.txt".into()],
            false,
        );
        let folder = std::path::PathBuf::from(r"D:\Folder\Subfolder");
        menu.open_for_sidebar_tree(eframe::egui::pos2(10.0, 20.0), folder.clone());
        assert_eq!(menu.origin, ContextMenuOrigin::SidebarTree);
        assert!(menu.origin.allows_paste());
        assert!(!menu.origin.uses_file_view_location());
        assert_eq!(menu.target_paths, vec![folder.clone()]);
        assert_eq!(menu.primary_is_directory, Some(true));
        assert_eq!(menu.operation_directory.as_deref(), folder.parent());
        assert!(menu.item_index.is_none());
        assert!(!menu.is_empty_area);
        menu.close();
        assert!(menu.target_paths.is_empty());
        assert!(menu.origin.uses_file_view_location());
    }

    #[test]
    fn distinguishes_generic_open_with_from_application_commands() {
        assert!(is_generic_open_with_command(
            Some("openas"),
            "Ignored label"
        ));
        assert!(is_generic_open_with_command(
            Some("OPENAS"),
            "Ignored label"
        ));
        assert!(is_generic_open_with_command(
            Some("open_with_shell_fallback"),
            "Ignored label"
        ));
        assert!(is_generic_open_with_command(None, "Open with..."));
        assert!(is_generic_open_with_command(None, "Abrir com\u{2026}"));
        assert!(is_generic_open_with_command(None, "  打开方式...  "));
        assert!(is_generic_open_with_command(None, "打开方式\u{2026}"));
        assert!(is_generic_open_with_command(None, "Открыть с помощью..."));
        assert!(is_generic_open_with_command(None, "открыть с помощью..."));
        assert!(!is_generic_open_with_command(
            Some("third_party"),
            "Open with..."
        ));
        assert!(!is_generic_open_with_command(
            Some("third_party"),
            "打开方式..."
        ));
        assert!(!is_generic_open_with_command(Some(""), "Open with..."));
        assert!(!is_generic_open_with_command(None, "Open with Zed"));
        assert!(!is_generic_open_with_command(None, "Open with Code"));
        assert!(!is_generic_open_with_command(None, "打开方式 Zed"));
    }

    #[test]
    fn empty_area_context_records_directory_target() {
        let mut state = ContextMenuState::default();
        state.open(
            eframe::egui::Pos2::ZERO,
            None,
            vec![std::path::PathBuf::from(r"C:\folder")],
            true,
        );

        assert_eq!(state.primary_is_directory, Some(true));
        assert_eq!(
            state.operation_directory,
            Some(std::path::PathBuf::from(r"C:\folder"))
        );
    }

    #[test]
    fn reopening_context_menu_requests_submenu_reset() {
        let mut state = ContextMenuState::default();

        state.open(eframe::egui::Pos2::ZERO, None, Vec::new(), true);
        assert!(state.take_submenu_reset_request());
        assert!(!state.take_submenu_reset_request());

        state.open(eframe::egui::pos2(10.0, 20.0), None, Vec::new(), true);
        assert!(state.is_open);
        assert!(state.take_submenu_reset_request());

        state.open_for_global_search(eframe::egui::Pos2::ZERO, Vec::new(), false);
        assert!(state.take_submenu_reset_request());
    }

    #[test]
    fn submenu_loads_are_deduplicated_until_completion() {
        let mut state = ContextMenuState::default();

        assert!(state.begin_submenu_load(42));
        assert!(!state.begin_submenu_load(42));
        state.finish_submenu_load(42);
        assert!(state.begin_submenu_load(42));
    }

    #[test]
    fn opening_and_closing_clear_pending_extract_all_waits() {
        let mut state = ContextMenuState {
            extract_all_pending_since: Some(std::time::Instant::now()),
            ..Default::default()
        };

        state.open(
            eframe::egui::Pos2::ZERO,
            None,
            vec![std::path::PathBuf::from(r"C:\archive.zip")],
            false,
        );
        assert!(state.extract_all_pending_since.is_none());

        state.extract_all_pending_since = Some(std::time::Instant::now());
        state.close();
        assert!(state.extract_all_pending_since.is_none());
    }
}
