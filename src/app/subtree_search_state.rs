//! Folder searches shown as "search results in <folder>" views.

use super::dual_panel::ActivePanel;
use crate::application::grouping::GroupProjection;
use eframe::egui;
use rustc_hash::FxHashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Weak};
use std::time::Instant;

pub(crate) const PREFERENCE_KEY: &str = "local_search_include_subfolders";

pub(crate) fn from_preference(value: Option<&str>) -> bool {
    value == Some("true")
}

/// One search; its view path names it by id.
pub(crate) struct SubtreeSearch {
    pub query: String,
    /// Set by the worker when it stopped at the result limit.
    pub truncated: Arc<AtomicBool>,
}

/// A column sort or a streamed folder can publish another order after the
/// first reveal. Remember only the result and which order already showed it.
pub(crate) struct RestoredResult {
    pub owner: (usize, ActivePanel, usize),
    pub path: PathBuf,
    /// None until navigation back from a recursive search finishes.
    pub projection: Option<Weak<GroupProjection>>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum SearchReveal {
    Select(PathBuf),
    Scroll,
}

pub(crate) struct SubtreeSearchState {
    pub searches: FxHashMap<u64, SubtreeSearch>,
    pub next_id: u64,
    /// When the typed query is due to be searched (debounce).
    pub due: Option<Instant>,
    pub restored: Option<RestoredResult>,
}

impl Default for SubtreeSearchState {
    fn default() -> Self {
        // Ids start from the clock so a view path kept in a restored session's
        // history never names a search made after the restart.
        let next_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_millis() as u64)
            .unwrap_or_default();
        Self {
            searches: FxHashMap::default(),
            next_id,
            due: None,
            restored: None,
        }
    }
}

impl SubtreeSearchState {
    /// Called before the toolbar handles this frame's edit, so the click or
    /// Escape that cleared the query cannot cancel its own reveal.
    pub(crate) fn cancel_reveal_on_input(&mut self, ctx: &egui::Context) {
        if self.restored.is_some()
            && ctx.input(|input| {
                input.pointer.any_pressed()
                    || input.events.iter().any(|event| match event {
                        egui::Event::Key { pressed, .. } => *pressed,
                        egui::Event::MouseWheel { delta, .. } => *delta != egui::Vec2::ZERO,
                        _ => false,
                    })
            })
        {
            self.restored = None;
        }
    }

    pub(crate) fn next_reveal(
        &mut self,
        owner: (usize, ActivePanel, usize),
        selection: Option<&Path>,
        loading: bool,
        projection: &Arc<GroupProjection>,
    ) -> Option<SearchReveal> {
        let result = self.restored.as_mut()?;
        let same_selection = match selection {
            Some(path) => path == result.path,
            None => result.projection.is_none(),
        };
        if owner != result.owner || !same_selection {
            self.restored = None;
            return None;
        }
        let action = match &result.projection {
            None if loading => return None,
            None => SearchReveal::Select(result.path.clone()),
            Some(last) if last.as_ptr() == Arc::as_ptr(projection) => return None,
            Some(_) => SearchReveal::Scroll,
        };
        result.projection = Some(Arc::downgrade(projection));
        Some(action)
    }

    pub(crate) fn add(&mut self, query: String) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.searches.insert(
            id,
            SubtreeSearch {
                query,
                truncated: Arc::default(),
            },
        );
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preference_defaults_to_off() {
        assert!(!from_preference(None));
        assert!(!from_preference(Some("false")));
        assert!(from_preference(Some("true")));
    }

    #[test]
    fn each_search_gets_its_own_id() {
        let mut state = SubtreeSearchState::default();
        let first = state.add("a".into());
        let second = state.add("b".into());
        assert_ne!(first, second);
        assert_eq!(state.searches[&second].query, "b");
    }

    #[test]
    fn clearing_search_follows_each_new_order_until_the_user_scrolls() {
        let owner = (1, ActivePanel::Left, 7);
        let target = Path::new("file.txt");
        let first = Arc::new(GroupProjection::default());
        let sorted = Arc::new(GroupProjection::default());
        let mut state = SubtreeSearchState {
            restored: Some(RestoredResult {
                owner,
                path: target.into(),
                projection: Some(Arc::downgrade(&first)),
            }),
            ..Default::default()
        };
        assert_eq!(state.next_reveal(owner, Some(target), false, &first), None);
        assert_eq!(
            state.next_reveal(owner, Some(target), false, &sorted),
            Some(SearchReveal::Scroll)
        );
        assert_eq!(state.next_reveal(owner, Some(target), false, &sorted), None);

        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, -1.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |_| state.cancel_reveal_on_input(&ctx));
        assert_eq!(state.next_reveal(owner, Some(target), false, &first), None);
    }

    #[test]
    fn a_pending_result_never_follows_another_panel_or_selection() {
        let owner = (1, ActivePanel::Left, 7);
        let target = Path::new("file.txt");
        for new_owner in [
            (2, ActivePanel::Left, 7),
            (1, ActivePanel::Right, 7),
            (1, ActivePanel::Left, 8),
            owner,
        ] {
            let mut state = SubtreeSearchState {
                restored: Some(RestoredResult {
                    owner,
                    path: target.into(),
                    projection: None,
                }),
                ..Default::default()
            };
            let rows = Arc::new(GroupProjection::default());
            assert_eq!(state.next_reveal(owner, None, true, &rows), None);
            assert_eq!(
                state.next_reveal(new_owner, None, false, &rows),
                (new_owner == owner).then(|| SearchReveal::Select(target.into()))
            );
            let other = Some(Path::new("other.txt"));
            assert_eq!(
                state.next_reveal(owner, other, false, &Arc::default()),
                None
            );
            assert!(state.restored.is_none());
        }
    }
}
