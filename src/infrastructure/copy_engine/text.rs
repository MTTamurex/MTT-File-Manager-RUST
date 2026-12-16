//! Retained operations can outlive a change of interface language.
use rust_i18n::t;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum OperationText {
    Plain(String),
    Key(&'static str),
    CleanupDrive(String),
    TransferError(String),
    TransferFailures(Arc<[mtt_copy_engine::ItemFailure]>),
    RecycleBin {
        error: Option<(&'static str, String)>,
        unconfirmed: bool,
    },
}

impl OperationText {
    pub fn localized(&self, locale: &str) -> String {
        self.localized_for_operation(locale, false)
    }

    pub(crate) fn localized_for_operation(&self, locale: &str, moving: bool) -> String {
        match self {
            Self::Plain(text) => text.clone(),
            Self::Key(key) => t!(*key, locale = locale).into_owned(),
            Self::CleanupDrive(drive) => {
                t!("cleanup.title_drive", locale = locale, drive = drive).into_owned()
            }
            Self::TransferError(error) => {
                let key = if moving {
                    "move_engine.failed_title"
                } else {
                    "copy_engine.error"
                };
                format!("{}: {error}", t!(key, locale = locale))
            }
            Self::TransferFailures(items) => {
                let key = if moving {
                    "move_engine.failed"
                } else {
                    "copy_engine.failed"
                };
                t!(key, locale = locale, count = items.len()).into_owned()
            }
            Self::RecycleBin { error, unconfirmed } => {
                let mut lines = Vec::new();
                if let Some((key, error)) = error {
                    lines.push(t!(*key, locale = locale, error = error).into_owned());
                }
                if *unconfirmed {
                    lines.push(
                        t!("operations.empty_recycle_bin_unconfirmed", locale = locale)
                            .into_owned(),
                    );
                }
                lines.join("\n")
            }
        }
    }
}
