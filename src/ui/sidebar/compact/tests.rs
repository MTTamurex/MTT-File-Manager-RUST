use super::{drives, places, tags};
use crate::app::state::sidebar_tree_state::SidebarTreeState;
use crate::domain::cloud_root::CloudRoot;
use crate::domain::file_tag::{FileTag, TagColor};
use crate::domain::network_location::{NetworkLocation, NetworkLocationKind};
use crate::infrastructure::directory_cache::DirectoryCache;
use crate::ui::sidebar::{SidebarAction, SidebarContext};
use eframe::egui;
use rustc_hash::FxHashMap;
use std::collections::HashMap;
use std::sync::Arc;

const DRIVE: &str = "C:\\";
const CLOUD: &str = r"C:\Cloud";
const NETWORK: &str = r"\\server\share\folder";
const TAG_ID: i64 = 7;

#[derive(Clone, Copy)]
enum Group {
    ThisPc,
    Drive,
    Cloud,
    Network,
    Tag,
}

struct Gestures {
    renaming: bool,
    dragging: bool,
}

const FREE: Gestures = Gestures {
    renaming: false,
    dragging: false,
};

/// Renders one group alone, so its single cell sits at the top, and presses
/// and releases `button` in that cell.
fn click(group: Group, button: egui::PointerButton, gestures: Gestures) -> Option<SidebarAction> {
    let ctx = crate::ui::components::settings_ui::context_with_icon_font();
    let disks = vec![(DRIVE.to_string(), "Local Disk".to_string())];
    let clouds = vec![CloudRoot::windows_cloud_files(
        CLOUD.into(),
        "Cloud".into(),
        None,
    )];
    let locations = vec![NetworkLocation {
        kind: NetworkLocationKind::FolderShortcut,
        shortcut_path: r"C:\Network Shortcuts\Network Folder".into(),
        path: NETWORK.into(),
        label: "Network Folder".into(),
    }];
    let tags = FxHashMap::from_iter([(
        TAG_ID,
        FileTag {
            id: TAG_ID,
            name: "Tag Name".into(),
            color: TagColor::Blue,
            position: 0,
            parent_id: None,
        },
    )]);
    let tree = SidebarTreeState::new(Arc::new(DirectoryCache::new()));
    let drive_info = HashMap::new();
    let mounted = HashMap::new();
    let counts = FxHashMap::default();
    let collapsed = rustc_hash::FxHashSet::default();
    let mut icon_loader =
        crate::ui::icon_loader::IconLoader::with_cached_test_icons(&ctx, &[DRIVE, CLOUD]);
    let mut render = |ui: &mut egui::Ui| {
        ui.set_width(super::COMPACT_WIDTH);
        let mut sidebar = SidebarContext {
            disks: &disks,
            drive_info_cache: &drive_info,
            cloud_roots: &clouds,
            network_locations: &locations,
            current_path: "D:\\",
            context_selection: None,
            is_computer_view: false,
            is_recycle_bin_view: false,
            computer_icon: None,
            is_renaming: gestures.renaming,
            icon_loader: &mut icon_loader,
            pinned_folders: &[],
            folder_groups: &[],
            is_item_dragging: gestures.dragging,
            can_drop_items_to_recycle_bin: false,
            is_folder_dragging: false,
            dragging_path: None,
            show_recycle_bin: false,
            show_quick_access: false,
            show_tags: true,
            collapse_quick_access: false,
            collapse_cloud_drives: false,
            collapse_local_disks: false,
            collapse_network_drives: false,
            collapse_network_locations: false,
            sidebar_renaming: None,
            sidebar_rename_focus: false,
            folder_rename: None,
            mounted_iso_drives: &mounted,
            tree_state: &tree,
            tag_definitions: &tags,
            sidebar_tag_ids: &[TAG_ID],
            tag_counts: &counts,
            subtree_tag_counts: &counts,
            sidebar_tags_collapsed: &collapsed,
            active_tag_filter: None,
            collapse_tags: false,
        };
        let mut action = None;
        match group {
            Group::ThisPc => places::this_pc(ui, &mut sidebar, &mut action),
            Group::Drive => drives::drives(ui, &mut sidebar, &mut action),
            Group::Cloud => drives::cloud_roots(ui, &mut sidebar, &mut action),
            Group::Network => drives::network_locations(ui, &mut sidebar, &mut action),
            Group::Tag => tags::render(ui, &mut sidebar, &mut action),
        }
        action
    };
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        let _ = render(ui);
    });
    let pos = egui::pos2(super::COMPACT_WIDTH / 2.0, 18.0);
    let mut result = None;
    for pressed in [true, false] {
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                if let Some(action) = render(ui) {
                    result = Some(action);
                }
            },
        );
    }
    result
}

#[test]
fn a_click_opens_the_item_and_a_middle_click_opens_it_in_a_new_tab() {
    use egui::PointerButton::{Middle, Primary};
    assert!(matches!(
        click(Group::ThisPc, Primary, FREE),
        Some(SidebarAction::NavigateToComputer)
    ));
    for (group, path) in [
        (Group::Drive, DRIVE),
        (Group::Cloud, CLOUD),
        (Group::Network, NETWORK),
    ] {
        assert!(
            matches!(click(group, Primary, FREE), Some(SidebarAction::NavigateTo(p)) if p == path)
        );
        assert!(
            matches!(click(group, Middle, FREE), Some(SidebarAction::OpenInNewTab(p)) if p == path)
        );
    }
    assert!(matches!(
        click(Group::Tag, Primary, FREE),
        Some(SidebarAction::FilterByTag(Some(TAG_ID)))
    ));
    assert!(matches!(
        click(Group::Tag, Middle, FREE),
        Some(SidebarAction::OpenInNewTab(path))
            if path == crate::domain::special_paths::tag_view_path(TAG_ID)
    ));
}

#[test]
fn a_right_click_opens_the_same_menu_as_the_full_row() {
    use egui::PointerButton::Secondary;
    assert!(matches!(
        click(Group::ThisPc, Secondary, FREE),
        Some(SidebarAction::OpenComputerContextMenu)
    ));
    assert!(matches!(
        click(Group::Drive, Secondary, FREE),
        Some(SidebarAction::OpenDriveContextMenu(path)) if path == DRIVE
    ));
    for group in [Group::Cloud, Group::Network] {
        assert!(matches!(
            click(group, Secondary, FREE),
            Some(SidebarAction::OpenTreeContextMenu(_))
        ));
    }
}

#[test]
fn renaming_or_dragging_blocks_navigation_and_dragged_items_drop_on_drives() {
    use egui::PointerButton::Primary;
    let renaming = Gestures {
        renaming: true,
        dragging: false,
    };
    assert!(click(Group::Drive, Primary, renaming).is_none());
    let dragging = || Gestures {
        renaming: false,
        dragging: true,
    };
    assert!(click(Group::ThisPc, Primary, dragging()).is_none());
    assert!(matches!(
        click(Group::Drive, Primary, dragging()),
        Some(SidebarAction::DropItemsTo(path)) if path == DRIVE
    ));
}
