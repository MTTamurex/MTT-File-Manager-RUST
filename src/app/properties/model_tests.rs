use super::{AttributeChoice, Load, Tab, WindowModel};
use crate::infrastructure::windows::file_properties::attributes::{AttributeChange, Attributes};
use crate::infrastructure::windows::file_properties::general::GeneralInfo;
use crate::infrastructure::windows::file_properties::signature::{EmbeddedSignature, Trust};
use crate::infrastructure::windows::file_properties::PropertiesTarget;
use std::path::PathBuf;

fn attributes(read_only: bool, hidden: bool) -> Attributes {
    Attributes {
        read_only,
        hidden,
        indexed: true,
        ..Attributes::default()
    }
}

#[test]
fn differing_items_are_mixed() {
    let choice = AttributeChoice::of(&[attributes(true, false), attributes(true, true)]);
    assert_eq!(choice.read_only, Some(true));
    assert_eq!(choice.hidden, None);
    assert_eq!(choice.indexed, Some(true));
}

#[test]
fn only_changed_boxes_become_a_change() {
    let baseline = AttributeChoice::of(&[attributes(false, false), attributes(false, true)]);
    let mut edited = baseline;
    edited.read_only = Some(true);
    assert_eq!(
        edited.change_from(&baseline),
        AttributeChange {
            read_only: Some(true),
            ..AttributeChange::default()
        }
    );
    // A mixed box left alone changes nothing.
    assert!(baseline.change_from(&baseline).is_empty());
}

#[test]
fn tabs_follow_the_selection() {
    let mut file = WindowModel::new(PropertiesTarget::File(PathBuf::from("C:\\file.txt")));
    assert_eq!(
        file.tabs(),
        vec![Tab::General, Tab::Security, Tab::Details, Tab::Hashes]
    );
    file.signature = Load::Ready(Some(EmbeddedSignature {
        trust: Trust::Trusted,
        certificate: None,
        hash_algorithm: None,
        countersigned_at: None,
    }));
    assert_eq!(file.tabs()[1], Tab::Signatures);
    let multi = WindowModel::new(PropertiesTarget::Multi(vec![
        PathBuf::from("C:\\a.txt"),
        PathBuf::from("C:\\b.txt"),
    ]));
    assert_eq!(multi.tabs(), vec![Tab::General]);
    let drive = WindowModel::new(PropertiesTarget::Drive(PathBuf::from("C:\\")));
    assert_eq!(drive.tabs(), vec![Tab::General, Tab::Security]);
}

#[test]
fn only_folder_attribute_changes_ask_for_their_scope() {
    let mut model = WindowModel::new(PropertiesTarget::Folder(PathBuf::from("C:\\folder")));
    model.general = Load::Ready(vec![GeneralInfo {
        is_dir: true,
        ..GeneralInfo::default()
    }]);
    assert!(!model.changes_folder_attributes());
    model.edits.name = "renamed".into();
    assert!(!model.changes_folder_attributes());
    model.edits.attributes.hidden = Some(true);
    assert!(model.changes_folder_attributes());
}

#[test]
fn edits_make_the_window_dirty() {
    let mut model = WindowModel::new(PropertiesTarget::File(PathBuf::from("C:\\file.txt")));
    assert!(!model.is_dirty());
    model.edits.unblock = true;
    assert!(model.is_dirty());
}
