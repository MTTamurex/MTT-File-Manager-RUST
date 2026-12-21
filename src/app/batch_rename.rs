//! Batch rename state and name-generation logic.

mod dates;
mod destination_checks;
mod method;
mod plan;
mod preview;
mod renumber;
mod replace;
pub use dates::DayMonthOrder;
pub(crate) use destination_checks::{check_before_rename, CheckStatus};
use destination_checks::{DestinationChecks, Outcome};
pub use method::RenameMethod;
pub(crate) use plan::{order_batch_renames, temporary_name, PlannedRename};
pub(crate) use preview::PreviewStatus;
pub use replace::ReplaceOptions;

use rust_i18n::t;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

// ── Enums ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum NumberPosition {
    Suffix,
    Prefix,
}

impl NumberPosition {
    pub fn display_name(&self) -> String {
        match self {
            NumberPosition::Suffix => t!("batch_rename.pos_suffix").to_string(),
            NumberPosition::Prefix => t!("batch_rename.pos_prefix").to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NumberSeparator {
    Parentheses,
    Underscore,
    Dash,
    Space,
    None,
}

impl NumberSeparator {
    pub fn display_name(&self) -> String {
        match self {
            NumberSeparator::Parentheses => t!("batch_rename.sep_parentheses").to_string(),
            NumberSeparator::Underscore => t!("batch_rename.sep_underscore").to_string(),
            NumberSeparator::Dash => t!("batch_rename.sep_dash").to_string(),
            NumberSeparator::Space => t!("batch_rename.sep_space").to_string(),
            NumberSeparator::None => t!("batch_rename.sep_none").to_string(),
        }
    }
}

// ── PreviewRow ───────────────────────────────────────────────────────────────

/// One row in the live preview table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewRow {
    pub source: PathBuf,
    pub old_name: String,
    pub new_name: String,
    pub(crate) status: PreviewStatus,
}

// ── BatchRenameState ─────────────────────────────────────────────────────────

pub(crate) struct BatchRenameSource {
    pub(crate) path: PathBuf,
    /// `None` for a navigable archive entry of unknown physical kind.
    pub(crate) is_dir: Option<bool>,
}

#[derive(Debug)]
pub struct BatchRenameState {
    /// Ordered list of files to rename (user may reorder via drag).
    pub sources: Vec<PathBuf>,
    /// Sources that are folders, whose names have no extension.
    pub folders: HashSet<PathBuf>,
    /// Zero-sized archive entries need source metadata to disambiguate their kind.
    archive_sources: HashMap<PathBuf, Outcome>,
    pub method: RenameMethod,
    pub replace: ReplaceOptions,
    pub date_order: DayMonthOrder,
    /// Base name template (no extension).
    pub name_template: String,
    pub edit_individually: bool,
    pub individual_names: HashMap<PathBuf, String>,
    destination_checks: DestinationChecks,
    cached_preview: Option<(Arc<Vec<PreviewRow>>, CheckStatus, usize)>,
    pub(crate) confirming_preview: Option<Arc<Vec<PreviewRow>>>,
    pub(crate) window_size_initialized: bool,
    pub(crate) scroll_to_row: Option<usize>,
    /// A text field had keyboard focus at the end of the previous frame.
    pub(crate) editing_text: bool,
    pub position: NumberPosition,
    pub separator: NumberSeparator,
    pub start: u32,
    pub step: u32,
    /// Zero-padding width (0 = no padding).
    pub padding: usize,
    /// Source row for the active drag, `None` when idle.
    pub dragging_idx: Option<usize>,
}

impl BatchRenameState {
    pub(crate) fn from_selection(items: impl Iterator<Item = BatchRenameSource>) -> Option<Self> {
        let mut sources = Vec::new();
        let mut folders = HashSet::new();
        let mut archive_sources = HashMap::new();
        for item in items {
            match item.is_dir {
                Some(true) => {
                    folders.insert(item.path.clone());
                }
                None => {
                    archive_sources.insert(item.path.clone(), Outcome::Pending);
                }
                Some(false) => {}
            }
            sources.push(item.path);
        }
        if sources.len() < 2 {
            return None;
        }
        let mut state = Self::with_folders(sources, folders);
        state.archive_sources = archive_sources;
        Some(state)
    }

    /// Creates a new state seeded with `sources`, none of them folders.
    pub fn new(sources: Vec<PathBuf>) -> Self {
        Self::with_folders(sources, HashSet::new())
    }

    /// Creates a new state seeded with `sources`, of which `folders` are
    /// folders. The name template defaults to the first item's name without
    /// its extension; a folder's name has none.
    pub fn with_folders(sources: Vec<PathBuf>, folders: HashSet<PathBuf>) -> Self {
        let name_template = sources
            .first()
            .and_then(|path| {
                if folders.contains(path) {
                    path.file_name()
                } else {
                    path.file_stem()
                }
            })
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();

        Self {
            sources,
            folders,
            archive_sources: HashMap::new(),
            method: RenameMethod::Template,
            replace: ReplaceOptions::default(),
            date_order: DayMonthOrder::DayFirst,
            name_template,
            edit_individually: false,
            individual_names: HashMap::new(),
            destination_checks: DestinationChecks::default(),
            cached_preview: None,
            confirming_preview: None,
            window_size_initialized: false,
            scroll_to_row: None,
            editing_text: false,
            position: NumberPosition::Suffix,
            separator: NumberSeparator::Parentheses,
            start: 1,
            step: 1,
            padding: 0,
            dragging_idx: None,
        }
    }

    #[cfg(test)]
    pub fn compute_preview(&mut self) -> Vec<PreviewRow> {
        self.build_preview(|_, name| name, |probe| probe.run())
    }

    pub(crate) fn invalidate_preview(&mut self) {
        self.cached_preview = None;
    }

    pub(crate) fn live_preview(
        &mut self,
        normalize: impl FnMut(&Path, String) -> String,
    ) -> (Arc<Vec<PreviewRow>>, CheckStatus) {
        // Snapshot before rebuilding so worker progress during this pass
        // invalidates the cache on the next frame.
        let revision = self.destination_checks.revision();
        if let Some((rows, status, cached_revision)) = &self.cached_preview {
            if revision == *cached_revision
                && status.recheck_at.is_none_or(|at| Instant::now() < at)
            {
                return (Arc::clone(rows), *status);
            }
        }
        self.replace.refresh();
        let mut checks = std::mem::take(&mut self.destination_checks);
        // A confirmation uses one fresh round. Refreshing a completed check
        // while still collecting other results would make that round unstable.
        let refresh_existing = self.confirming_preview.is_none();
        let preview =
            Arc::new(self.build_preview(normalize, |probe| checks.lookup(probe, refresh_existing)));
        let status = checks.finish_frame();
        self.destination_checks = checks;
        self.cached_preview = Some((Arc::clone(&preview), status, revision));
        (preview, status)
    }

    pub(crate) fn request_apply(&mut self, preview: &Arc<Vec<PreviewRow>>) {
        self.destination_checks.restart();
        self.confirming_preview = Some(Arc::clone(preview));
        self.invalidate_preview();
    }

    pub(crate) fn confirm_apply(&mut self, preview: &[PreviewRow]) -> bool {
        let confirmed = self
            .confirming_preview
            .take()
            .is_some_and(|submitted| submitted.as_slice() == preview);
        if !confirmed {
            self.invalidate_preview();
        }
        confirmed
    }

    /// The template method's name for the item at `position`.
    fn template_name(&self, source: &Path, position: u64) -> String {
        let number = self.sequence_value(position);
        let number = format!("{number:0>width$}", width = self.padding);
        // A folder's name has no extension to keep.
        let ext = if self.folders.contains(source) {
            ""
        } else {
            source.extension().and_then(|s| s.to_str()).unwrap_or("")
        };
        self.build_new_name(&self.name_template, &number, ext)
    }

    // ── Private helpers ───────────────────────────────────────────────────────

    fn build_new_name(&self, base: &str, num_str: &str, ext: &str) -> String {
        let ext_suffix = if ext.is_empty() {
            String::new()
        } else {
            format!(".{}", ext)
        };

        match (&self.position, &self.separator) {
            (NumberPosition::Suffix, NumberSeparator::Parentheses) => {
                format!("{} ({}){}", base, num_str, ext_suffix)
            }
            (NumberPosition::Suffix, NumberSeparator::Underscore) => {
                format!("{}_{}{}", base, num_str, ext_suffix)
            }
            (NumberPosition::Suffix, NumberSeparator::Dash) => {
                format!("{}-{}{}", base, num_str, ext_suffix)
            }
            (NumberPosition::Suffix, NumberSeparator::Space) => {
                format!("{} {}{}", base, num_str, ext_suffix)
            }
            (NumberPosition::Suffix, NumberSeparator::None) => {
                format!("{}{}{}", base, num_str, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::Parentheses) => {
                format!("({}) {}{}", num_str, base, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::Underscore) => {
                format!("{}_{}{}", num_str, base, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::Dash) => {
                format!("{}-{}{}", num_str, base, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::Space) => {
                format!("{} {}{}", num_str, base, ext_suffix)
            }
            (NumberPosition::Prefix, NumberSeparator::None) => {
                format!("{}{}{}", num_str, base, ext_suffix)
            }
        }
    }
}

impl CheckStatus {
    pub(crate) fn poll_interval(self) -> Duration {
        if self.refreshing {
            Duration::from_millis(50)
        } else {
            self.recheck_at.map_or(Duration::from_secs(5), |at| {
                at.saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(1))
            })
        }
    }
}

#[cfg(test)]
mod tests;
