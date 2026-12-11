//! State of one Properties window, shared between its viewport and its loaders.
use crate::domain::list_columns::PropertyId;
use crate::infrastructure::windows::file_properties::attributes::{AttributeChange, Attributes};
use crate::infrastructure::windows::file_properties::details::{DetailRow, FieldKind};
use crate::infrastructure::windows::file_properties::drive::DriveFacts;
use crate::infrastructure::windows::file_properties::general::GeneralInfo;
use crate::infrastructure::windows::file_properties::hashes::Algorithm;
use crate::infrastructure::windows::file_properties::security::SecurityInfo;
use crate::infrastructure::windows::file_properties::signature::EmbeddedSignature;
use crate::infrastructure::windows::file_properties::PropertiesTarget;
use eframe::egui;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// Tabs, in the order Windows shows them; Hashes is MTT's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    General,
    Signatures,
    Security,
    Details,
    Hashes,
}

#[derive(Clone, Debug, Default)]
pub enum Load<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub size: u64,
    pub files: u64,
    pub folders: u64,
}

/// Decoded item icon, waiting to become a texture on the UI thread.
#[derive(Clone)]
pub struct IconImage {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// A checksum being computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HashJob {
    pub algorithm: Algorithm,
    pub done: u64,
    pub total: u64,
}

#[derive(Clone, Debug)]
pub struct Hashes {
    pub values: BTreeMap<Algorithm, String>,
    pub job: Option<HashJob>,
    pub error: Option<String>,
    /// Algorithm the menu shows.
    pub algorithm: Algorithm,
}

impl Default for Hashes {
    fn default() -> Self {
        Self {
            values: BTreeMap::new(),
            job: None,
            error: None,
            algorithm: Algorithm::Sha256,
        }
    }
}

/// Switch state; `None` is "mixed" across a multi-selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttributeChoice {
    pub read_only: Option<bool>,
    pub hidden: Option<bool>,
    pub archive: Option<bool>,
    pub indexed: Option<bool>,
    pub compressed: Option<bool>,
    pub encrypted: Option<bool>,
}

impl AttributeChoice {
    pub fn of(items: &[Attributes]) -> Self {
        let common = |get: fn(&Attributes) -> bool| {
            let mut values = items.iter().map(get);
            let first = values.next()?;
            values.all(|value| value == first).then_some(first)
        };
        Self {
            read_only: common(|a| a.read_only),
            hidden: common(|a| a.hidden),
            archive: common(|a| a.archive),
            indexed: common(|a| a.indexed),
            compressed: common(|a| a.compressed),
            encrypted: common(|a| a.encrypted),
        }
    }

    /// Only the switches the user changed.
    pub fn change_from(&self, baseline: &Self) -> AttributeChange {
        let changed = |now: Option<bool>, before: Option<bool>| now.filter(|_| now != before);
        AttributeChange {
            read_only: changed(self.read_only, baseline.read_only),
            hidden: changed(self.hidden, baseline.hidden),
            archive: changed(self.archive, baseline.archive),
            indexed: changed(self.indexed, baseline.indexed),
            compressed: changed(self.compressed, baseline.compressed),
            encrypted: changed(self.encrypted, baseline.encrypted),
        }
    }
}

/// What the user changed and has not applied yet (OK / Apply).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edits {
    /// File or folder name, or the drive label.
    pub name: String,
    pub attributes: AttributeChoice,
    pub unblock: bool,
    /// Details values by property, with how each is edited.
    pub details: HashMap<PropertyId, (FieldKind, String)>,
}

/// Dialogs shown over the General tab, as Windows does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    /// Advanced Attributes, editing a copy until its OK.
    Advanced(AttributeChoice),
    /// Folders changed: this folder only, or its contents too. Closes the
    /// window afterwards when `close` is set (OK rather than Apply).
    ConfirmScope { recursive: bool, close: bool },
}

/// The viewport's native window, found by title, and the theme on its title bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeFrame {
    pub hwnd: Option<isize>,
    /// `(dark, caption color)` last applied.
    pub painted: Option<(bool, Option<[u8; 3]>)>,
}

/// Work only the main window can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Rename { path: PathBuf, new_name: String },
    WindowsSheet(Vec<PathBuf>),
    SaveSize([f32; 2]),
}

pub struct WindowModel {
    pub target: PropertiesTarget,
    pub tab: Tab,
    pub general: Load<Vec<GeneralInfo>>,
    pub drive: Load<DriveFacts>,
    pub totals: Load<Totals>,
    pub details: Load<Vec<DetailRow>>,
    pub security: Load<SecurityInfo>,
    pub signature: Load<Option<EmbeddedSignature>>,
    pub hashes: Hashes,
    pub dialog: Option<Dialog>,
    pub icon: Option<IconImage>,
    /// The icon's texture, with the key of the icon it was made from.
    pub texture: Option<(u64, egui::TextureHandle)>,
    /// The icon as the window's own (title bar, taskbar), with the key of
    /// the icon it was built from.
    pub window_icon: Option<(u64, std::sync::Arc<egui::IconData>)>,
    pub edits: Edits,
    pub baseline: Edits,
    pub applying: bool,
    /// A Windows permission dialog is open over the window.
    pub editing_security: bool,
    /// OK was pressed: close once the changes are saved.
    pub close_when_applied: bool,
    pub error: Option<String>,
    pub requests: Vec<Request>,
    pub closed: bool,
    pub focus: bool,
    /// Size last reported by the viewport, in points.
    pub size: Option<[f32; 2]>,
    /// Window title last sent to the OS.
    pub title_sent: String,
    /// Native window and the theme last painted on its title bar.
    pub native: NativeFrame,
    /// Stops loads when the window closes.
    pub cancel: Arc<AtomicBool>,
    pub hash_cancel: Arc<AtomicBool>,
    /// Loads from before a reload are dropped.
    pub generation: u64,
}

impl WindowModel {
    pub fn new(target: PropertiesTarget) -> Self {
        Self {
            target,
            tab: Tab::General,
            general: Load::Idle,
            drive: Load::Idle,
            totals: Load::Idle,
            details: Load::Idle,
            security: Load::Idle,
            signature: Load::Idle,
            hashes: Hashes::default(),
            dialog: None,
            icon: None,
            texture: None,
            window_icon: None,
            edits: Edits::default(),
            baseline: Edits::default(),
            applying: false,
            editing_security: false,
            close_when_applied: false,
            error: None,
            requests: Vec::new(),
            closed: false,
            focus: false,
            size: None,
            title_sent: String::new(),
            native: Default::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            hash_cancel: Arc::new(AtomicBool::new(false)),
            generation: 0,
        }
    }

    /// Tabs that apply to this selection, in order.
    pub fn tabs(&self) -> Vec<Tab> {
        match &self.target {
            PropertiesTarget::File(_) => {
                let mut tabs = vec![Tab::General];
                if matches!(self.signature, Load::Ready(Some(_))) {
                    tabs.push(Tab::Signatures);
                }
                tabs.extend([Tab::Security, Tab::Details, Tab::Hashes]);
                tabs
            }
            PropertiesTarget::Folder(_) | PropertiesTarget::Drive(_) => {
                vec![Tab::General, Tab::Security]
            }
            PropertiesTarget::Multi(_) => vec![Tab::General],
        }
    }

    /// Attribute changes that would reach folders, which ask for their scope.
    pub fn changes_folder_attributes(&self) -> bool {
        let folders = self
            .general
            .ready()
            .is_some_and(|infos| infos.iter().any(|info| info.is_dir && !info.is_link));
        folders
            && !self
                .edits
                .attributes
                .change_from(&self.baseline.attributes)
                .is_empty()
    }

    pub fn is_dirty(&self) -> bool {
        self.edits != self.baseline
    }

    /// Display name of the item, for the title and header.
    pub fn title_name(&self) -> String {
        match &self.target {
            PropertiesTarget::Drive(path) => self
                .drive
                .ready()
                .map(|drive| {
                    if drive.label.is_empty() {
                        drive.root.clone()
                    } else {
                        format!("{} ({})", drive.label, drive.root.trim_end_matches('\\'))
                    }
                })
                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
            PropertiesTarget::File(path) | PropertiesTarget::Folder(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
            PropertiesTarget::Multi(paths) => paths
                .first()
                .and_then(|path| path.file_name())
                .map(|name| format!("{}, â€¦", name.to_string_lossy()))
                .unwrap_or_default(),
        }
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
