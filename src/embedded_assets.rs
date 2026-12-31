/// Embedded assets module
/// This module contains all assets embedded at compile time to make the executable portable
// Embed the Remix Icon font
pub const REMIXICON_TTF: &[u8] = include_bytes!("../assets/remixicon.ttf");

// Embed application icon (PNG)
pub const APP_ICON_PNG: &[u8] = include_bytes!("../appicon.png");

// Pre-sized 256x256 application icon for window title bar (avoids runtime resize).
pub const APP_ICON_256_PNG: &[u8] = include_bytes!("../assets/appicon_256.png");

// Embed folder composition layers (PNG, both 512px wide)
pub const FOLDER_BACK_PNG: &[u8] = include_bytes!("../assets/folder_back_512.png");
pub const FOLDER_FRONT_PNG: &[u8] = include_bytes!("../assets/folder_front_512.png");
pub const PAPER_SHEET_PNG: &[u8] = include_bytes!("../assets/paper_sheet.png");

// Embed SVG icons
pub const ICON_ACTIONS: &[u8] = include_bytes!("../assets/icons/actions.svg");
pub const ICON_BROOM: &[u8] = include_bytes!("../assets/broom_new.svg");
// Lucide `command` glyph, shown in every icon pack (see assets/icons/ICON-PACKS.md).
pub const ICON_COMMAND: &[u8] = include_bytes!("../assets/icons/command.svg");
pub const ICON_COMPRESS: &[u8] = include_bytes!("../assets/icons/compress.svg");
pub const ICON_COPY: &[u8] = include_bytes!("../assets/icons/copy_duotone_black_blue_lighter2.svg");
pub const ICON_CUT: &[u8] = include_bytes!("../assets/icons/cut_duotone_black_blue_lighter2.svg");
pub const ICON_DELETE: &[u8] = include_bytes!("../assets/icons/delete.svg");
pub const ICON_DRIVE: &[u8] = include_bytes!("../assets/icons/drive.svg");
pub const ICON_DISK_ANALYSIS: &[u8] = include_bytes!("../assets/icons/disk_analysis.svg");
pub const ICON_EXTERNAL_LINK: &[u8] = include_bytes!("../assets/icons/external-link.svg");
pub const ICON_EYE: &[u8] = include_bytes!("../assets/icons/eye.svg");
pub const ICON_EXTRACT_ALL: &[u8] = include_bytes!("../assets/icons/extract_all.svg");
pub const ICON_EXPORT_LISTING: &[u8] = include_bytes!("../assets/icons/export_listing.svg");
pub const ICON_FOLDER: &[u8] = include_bytes!("../assets/icons/folder.svg");
pub const ICON_FOLDER_FILLED: &[u8] = include_bytes!("../assets/icons/folder_filled.svg");
pub const ICON_FOLDER_NEW: &[u8] =
    include_bytes!("../assets/icons/folder_new_duotone_black_blue_lighter2.svg");
pub const ICON_HEADPHONES: &[u8] = include_bytes!("../assets/icons/headphones.svg");
pub const ICON_HOME: &[u8] = include_bytes!("../assets/icons/home.svg");
pub const ICON_INFO: &[u8] = include_bytes!("../assets/icons/info.svg");
pub const ICON_LANGUAGES: &[u8] = include_bytes!("../assets/icons/languages.svg");
pub const ICON_LOCK: &[u8] = include_bytes!("../assets/icons/lock.svg");
pub const ICON_LOCK_OPEN: &[u8] = include_bytes!("../assets/icons/lock_open.svg");
pub const ICON_MAXIMIZE: &[u8] = include_bytes!("../assets/icons/maximize.svg");
pub const ICON_MINIMIZE: &[u8] = include_bytes!("../assets/icons/minimize.svg");
pub const ICON_MINIMIZE_2: &[u8] = include_bytes!("../assets/icons/minimize_2.svg");
pub const ICON_NAV_BACK: &[u8] = include_bytes!("../assets/icons/nav_back.svg");
pub const ICON_NAV_FORWARD: &[u8] = include_bytes!("../assets/icons/nav_forward.svg");
pub const ICON_NAV_UP: &[u8] = include_bytes!("../assets/icons/nav_up.svg");
pub const ICON_PASTE: &[u8] =
    include_bytes!("../assets/icons/paste_duotone_black_blue_lighter2.svg");
pub const ICON_PAUSE: &[u8] = include_bytes!("../assets/icons/pause.svg");
pub const ICON_PIN: &[u8] = include_bytes!("../assets/icons/pin.svg");
pub const ICON_PLAY: &[u8] = include_bytes!("../assets/icons/play.svg");
pub const ICON_PROPERTIES: &[u8] = include_bytes!("../assets/icons/properties.svg");
pub const ICON_REFRESH: &[u8] = include_bytes!("../assets/icons/refresh.svg");
pub const ICON_SORT: &[u8] = include_bytes!("../assets/icons/sort.svg");
pub const ICON_GROUP: &[u8] = include_bytes!("../assets/icons/group.svg");
pub const ICON_RENAME: &[u8] =
    include_bytes!("../assets/icons/rename_duotone_black_blue_lighter2.svg");
pub const ICON_SEARCH: &[u8] = include_bytes!("../assets/icons/search.svg");
pub const ICON_SEARCH_COMPUTER: &[u8] = include_bytes!("../assets/icons/search_computer.svg");
pub const ICON_SELECT_ALL: &[u8] = include_bytes!("../assets/icons/select_all.svg");
pub const ICON_SELECT_NONE: &[u8] = include_bytes!("../assets/icons/select_none.svg");
pub const ICON_INVERT_SELECTION: &[u8] = include_bytes!("../assets/icons/invert_selection.svg");
pub const ICON_SETTINGS: &[u8] = include_bytes!("../assets/icons/settings.svg");
pub const ICON_TAG: &[u8] = include_bytes!("../assets/icons/tag.svg");
pub const ICON_TERMINAL: &[u8] = include_bytes!("../assets/icons/terminal.svg");
pub const ICON_SIDEBAR_LEFT_PANEL: &[u8] = include_bytes!("../assets/icons/sidebar_left_panel.svg");
pub const ICON_DUAL_PANEL: &[u8] = include_bytes!("../assets/icons/dual_panel.svg");
pub const ICON_IMAGE: &[u8] = include_bytes!("../assets/icons/image.svg");
pub const ICON_VIEW_GRID: &[u8] = include_bytes!("../assets/icons/view_grid.svg");
pub const ICON_VIEW_LIST: &[u8] = include_bytes!("../assets/icons/view_list.svg");
pub const ICON_VIEW_COLUMNS: &[u8] = include_bytes!("../assets/icons/view_columns.svg");
pub const ICON_VIEW_DETAILS: &[u8] = include_bytes!("../assets/icons/view_details.svg");
pub const ICON_VIEW_MILLER: &[u8] = include_bytes!("../assets/icons/view_miller.svg");
pub const ICON_VOL_HIGH: &[u8] = include_bytes!("../assets/icons/vol_high.svg");
pub const ICON_VOL_MUTE: &[u8] = include_bytes!("../assets/icons/vol_mute.svg");

pub(crate) mod icon_packs;

/// SVG bytes of `name` in `style`, falling back to the default (Windows) icon.
pub fn icon_svg(
    style: crate::domain::icon_pack::IconStyle,
    name: &str,
) -> Option<std::borrow::Cow<'static, [u8]>> {
    icon_packs::svg(style, name).or_else(|| get_icon(name).map(std::borrow::Cow::Borrowed))
}

/// Get embedded SVG icon by name
pub fn get_icon(name: &str) -> Option<&'static [u8]> {
    match name {
        "actions" => Some(ICON_ACTIONS),
        "broom" => Some(ICON_BROOM),
        "command" => Some(ICON_COMMAND),
        "compress" => Some(ICON_COMPRESS),
        "copy" => Some(ICON_COPY),
        "cut" => Some(ICON_CUT),
        "delete" => Some(ICON_DELETE),
        "drive" => Some(ICON_DRIVE),
        "disk_analysis" => Some(ICON_DISK_ANALYSIS),
        "eye" => Some(ICON_EYE),
        "extract_all" => Some(ICON_EXTRACT_ALL),
        "export_listing" => Some(ICON_EXPORT_LISTING),
        "external-link" => Some(ICON_EXTERNAL_LINK),
        "folder" => Some(ICON_FOLDER),
        "folder_filled" => Some(ICON_FOLDER_FILLED),
        "folder_new" => Some(ICON_FOLDER_NEW),
        "headphones" => Some(ICON_HEADPHONES),
        "home" => Some(ICON_HOME),
        "info" => Some(ICON_INFO),
        "languages" => Some(ICON_LANGUAGES),
        "lock" => Some(ICON_LOCK),
        "lock_open" => Some(ICON_LOCK_OPEN),
        "maximize" => Some(ICON_MAXIMIZE),
        "minimize" => Some(ICON_MINIMIZE),
        "minimize_2" => Some(ICON_MINIMIZE_2),
        "nav_back" => Some(ICON_NAV_BACK),
        "nav_forward" => Some(ICON_NAV_FORWARD),
        "nav_up" => Some(ICON_NAV_UP),
        "paste" => Some(ICON_PASTE),
        "pause" => Some(ICON_PAUSE),
        "pin" => Some(ICON_PIN),
        "play" => Some(ICON_PLAY),
        "properties" => Some(ICON_PROPERTIES),
        "refresh" => Some(ICON_REFRESH),
        "sort" => Some(ICON_SORT),
        "group" => Some(ICON_GROUP),
        "rename" => Some(ICON_RENAME),
        "search" => Some(ICON_SEARCH),
        "search_computer" => Some(ICON_SEARCH_COMPUTER),
        "select_all" => Some(ICON_SELECT_ALL),
        "select_none" => Some(ICON_SELECT_NONE),
        "invert_selection" => Some(ICON_INVERT_SELECTION),
        "settings" => Some(ICON_SETTINGS),
        "tag" => Some(ICON_TAG),
        "terminal" => Some(ICON_TERMINAL),
        "sidebar_left_panel" => Some(ICON_SIDEBAR_LEFT_PANEL),
        "dual_panel" => Some(ICON_DUAL_PANEL),
        "image" => Some(ICON_IMAGE),
        "view_grid" => Some(ICON_VIEW_GRID),
        "view_list" => Some(ICON_VIEW_LIST),
        "view_columns" => Some(ICON_VIEW_COLUMNS),
        "view_details" => Some(ICON_VIEW_DETAILS),
        "view_miller" => Some(ICON_VIEW_MILLER),
        "vol_high" => Some(ICON_VOL_HIGH),
        "vol_mute" => Some(ICON_VOL_MUTE),
        _ => None,
    }
}
