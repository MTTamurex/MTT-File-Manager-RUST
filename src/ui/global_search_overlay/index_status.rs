//! The index status shown beside the Global Search title.
//!
//! Two indexes answer MTT searches: the search service, and this app's own
//! index of drives the service cannot see (for example encrypted virtual
//! drives). The status combines both.

use rust_i18n::t;
use std::borrow::Cow;
use std::time::Duration;

use super::filters::format_exact_number;
use crate::app::global_search_state::GlobalSearchState;
use crate::workers::global_search_worker::{SearchEngine, SearchSource};

/// Within this time after opening, a missing service is still starting.
const SERVICE_STARTUP_GRACE_SECS: u64 = 8;

#[derive(Debug, PartialEq, Eq)]
enum Headline {
    ServiceStarting,
    ServiceOffline,
    /// The service does not answer, but this app's own index has items.
    AppIndexOnly {
        count: u64,
        service_starting: bool,
    },
    /// No drive is indexed: every drive has indexing turned off.
    IndexingOff,
    /// Nothing searchable yet, and an index is being built.
    Preparing,
    Indexing(u64),
    Indexed(u64),
}

/// What the two indexes report, reduced to what the status needs.
#[derive(Debug, Default)]
struct Counts {
    /// The service answers, or this app's own index has items.
    available: bool,
    service_available: bool,
    service_total: u64,
    service_scanning: bool,
    /// The service looked for drives and found none to index.
    service_has_nothing: bool,
    app_total: u64,
    app_scanning: bool,
    /// Drives with indexing on that this app indexes itself.
    app_drives: usize,
}

/// One piece of the status line; `problem` pieces use the error color.
pub(super) struct StatusPart {
    pub(super) text: Cow<'static, str>,
    pub(super) problem: bool,
}

pub(super) fn status(search: &GlobalSearchState) -> Vec<StatusPart> {
    let part = |text, problem| StatusPart { text, problem };
    match current(search) {
        Headline::ServiceStarting => vec![part(t!("search.service_starting"), false)],
        Headline::ServiceOffline => vec![part(t!("search.service_offline"), true)],
        Headline::AppIndexOnly {
            count,
            service_starting,
        } => {
            // Searches still cover the app's own drives; say both.
            let service = if service_starting {
                part(t!("search.service_starting"), false)
            } else {
                part(t!("search.service_offline"), true)
            };
            vec![
                part(
                    t!("search.indexed_files", count = format_exact_number(count)),
                    false,
                ),
                service,
            ]
        }
        Headline::IndexingOff => vec![part(t!("search.indexing_off"), false)],
        Headline::Preparing => vec![part(t!("search.index_preparing"), false)],
        Headline::Indexing(count) => vec![part(
            t!("search.indexing_files", count = format_exact_number(count)),
            false,
        )],
        Headline::Indexed(count) => vec![part(
            t!("search.indexed_files", count = format_exact_number(count)),
            false,
        )],
    }
}

/// What a search with no results says about the MTT service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ServiceState {
    Ready,
    Starting,
    Offline,
    /// Results may be missing until the index is complete.
    Indexing,
}

pub(super) fn service_state(search: &GlobalSearchState) -> ServiceState {
    match current(search) {
        Headline::ServiceStarting => ServiceState::Starting,
        Headline::ServiceOffline => ServiceState::Offline,
        Headline::Preparing | Headline::Indexing(_) => ServiceState::Indexing,
        Headline::AppIndexOnly { .. } | Headline::IndexingOff | Headline::Indexed(_) => {
            ServiceState::Ready
        }
    }
}

fn current(search: &GlobalSearchState) -> Headline {
    let service_starting =
        search.opened_at.elapsed() < Duration::from_secs(SERVICE_STARTUP_GRACE_SECS);
    headline(&counts(search), service_starting)
}

/// Whether the last search, or the next one, uses the MTT index.
pub(super) fn searches_mtt(search: &GlobalSearchState) -> bool {
    match search.result_source {
        Some(source) => source != SearchSource::Everything,
        None => search.engine == SearchEngine::Mtt,
    }
}

/// Whether an empty MTT result means there was nothing to search: no drive
/// is indexed, by the service or by this app.
pub(super) fn mtt_searches_nothing(search: &GlobalSearchState) -> bool {
    searches_mtt(search) && headline(&counts(search), false) == Headline::IndexingOff
}

fn counts(search: &GlobalSearchState) -> Counts {
    let app_drives: Vec<_> = search
        .session_status_volumes
        .iter()
        .filter(|volume| !crate::infrastructure::indexing_drives::is_disabled(volume.drive_letter))
        .collect();
    Counts {
        available: search.available,
        service_available: search.service_available,
        service_total: search.total_indexed,
        service_scanning: search.indexing_in_progress,
        service_has_nothing: crate::infrastructure::indexing_drives::indexes_nothing(),
        app_total: search.session_total_indexed,
        app_scanning: app_drives.iter().any(|volume| volume.scanning),
        app_drives: app_drives.len(),
    }
}

fn headline(counts: &Counts, service_starting: bool) -> Headline {
    if !counts.service_available {
        // Same rule as the search worker: it answers from this app's index
        // alone only when the service never reported indexed files, so
        // partial results are not shown as complete.
        return if counts.available && counts.service_total == 0 && counts.app_total > 0 {
            Headline::AppIndexOnly {
                count: counts.app_total,
                service_starting,
            }
        } else if service_starting {
            Headline::ServiceStarting
        } else {
            Headline::ServiceOffline
        };
    }
    // The service builds an index unless it found nothing to index.
    let service_preparing = counts.service_total == 0 && !counts.service_has_nothing;
    let total = counts.service_total + counts.app_total;
    if total == 0 {
        if counts.service_has_nothing && counts.app_drives == 0 {
            return Headline::IndexingOff;
        }
        if service_preparing || counts.app_scanning {
            return Headline::Preparing;
        }
        // Every indexed drive is empty or could not be read.
        return Headline::Indexed(0);
    }
    if counts.service_scanning || counts.app_scanning || service_preparing {
        Headline::Indexing(total)
    } else {
        Headline::Indexed(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn available() -> Counts {
        Counts {
            available: true,
            service_available: true,
            ..Counts::default()
        }
    }

    #[test]
    fn app_drives_are_counted_while_the_service_is_down_only_if_searched() {
        let app_only = Counts {
            available: true,
            app_total: 7,
            app_drives: 1,
            ..Counts::default()
        };
        assert_eq!(
            headline(&app_only, false),
            Headline::AppIndexOnly {
                count: 7,
                service_starting: false,
            }
        );
        // The service had indexed files: searches fail rather than return
        // only the app's drives, so the status says the service is offline.
        let service_had_files = Counts {
            service_total: 50,
            ..app_only
        };
        assert_eq!(
            headline(&service_had_files, false),
            Headline::ServiceOffline
        );
    }

    #[test]
    fn service_availability_comes_first() {
        assert_eq!(
            headline(&Counts::default(), true),
            Headline::ServiceStarting
        );
        assert_eq!(
            headline(&Counts::default(), false),
            Headline::ServiceOffline
        );
    }

    #[test]
    fn nothing_indexed_anywhere_is_indexing_off_only_when_nothing_will_be() {
        let off = Counts {
            service_has_nothing: true,
            ..available()
        };
        assert_eq!(headline(&off, false), Headline::IndexingOff);
        // The service has not found its drives yet.
        assert_eq!(headline(&available(), false), Headline::Preparing);
        let app_scanning = Counts {
            app_scanning: true,
            app_drives: 1,
            ..off
        };
        assert_eq!(headline(&app_scanning, false), Headline::Preparing);
    }

    #[test]
    fn drives_indexed_by_the_app_count_when_the_service_indexes_nothing() {
        let app_only = Counts {
            service_has_nothing: true,
            app_total: 7,
            app_drives: 1,
            ..available()
        };
        assert_eq!(headline(&app_only, false), Headline::Indexed(7));
        let app_rescanning = Counts {
            app_scanning: true,
            ..app_only
        };
        assert_eq!(headline(&app_rescanning, false), Headline::Indexing(7));
    }

    #[test]
    fn totals_add_both_indexes_and_show_progress_from_either() {
        let both = Counts {
            service_total: 10,
            app_total: 5,
            app_drives: 1,
            ..available()
        };
        assert_eq!(headline(&both, false), Headline::Indexed(15));
        let service_scanning = Counts {
            service_scanning: true,
            ..both
        };
        assert_eq!(headline(&service_scanning, false), Headline::Indexing(15));
        // App drives are searchable while the service builds its first index.
        let service_preparing = Counts {
            service_total: 0,
            ..both
        };
        assert_eq!(headline(&service_preparing, false), Headline::Indexing(5));
    }
}
