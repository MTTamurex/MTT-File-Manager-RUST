use super::{validate_action_binding, ShortcutAction, ShortcutBinding, ShortcutBindings};
use eframe::egui::Key;
use std::collections::HashMap;

// Older installations may already use the defaults added with these actions.
const ADDED_ACTIONS: [ShortcutAction; 9] = [
    ShortcutAction::CommandPalette,
    ShortcutAction::OpenSettings,
    ShortcutAction::InvertSelection,
    ShortcutAction::TogglePreviewPanel,
    ShortcutAction::ToggleLeftSidebar,
    ShortcutAction::ToggleDualPanel,
    ShortcutAction::Undo,
    ShortcutAction::ToggleCommandBar,
    ShortcutAction::AddToShelf,
];

impl ShortcutBindings {
    pub fn from_preferences(prefs: &HashMap<String, String>) -> Self {
        Self::resolve_preferences(prefs).0
    }

    /// An edit can free a previously occupied default. Keep the alternative
    /// the user saw, even when its original conflict no longer exists.
    pub(crate) fn recovered_preferences(
        prefs: &HashMap<String, String>,
    ) -> Vec<(&'static str, String)> {
        let (resolved, stored) = Self::resolve_preferences(prefs);
        resolved.changes_since(&stored).collect()
    }

    fn resolve_preferences(prefs: &HashMap<String, String>) -> (Self, Self) {
        let mut stored = Self::default();
        let mut configured = [false; ShortcutAction::COUNT];
        for action in ShortcutAction::CONFIGURABLE {
            let Some(candidate) = prefs
                .get(action.preference_key())
                .and_then(|raw| ShortcutBinding::parse(raw))
            else {
                continue;
            };
            if validate_action_binding(action, candidate).is_ok() {
                stored.set(action, candidate);
                configured[action.index()] = true;
            }
        }
        let mut bindings = stored.clone();
        for action in ADDED_ACTIONS {
            if !configured[action.index()] {
                bindings.restore_missing(action);
            }
        }

        // Keep valid swaps. For duplicates the default owner wins, then the
        // first action in registry order. Restoring a default may expose a
        // second collision, but every loser ends up with a permanent binding.
        while let Some(loser) = ShortcutAction::CONFIGURABLE.into_iter().find(|&action| {
            !bindings.is_default(action)
                && ShortcutAction::ALL.into_iter().any(|other| {
                    other != action
                        && bindings.get(other) == bindings.get(action)
                        && (bindings.is_default(other) || other.index() < action.index())
                })
        }) {
            bindings.restore_missing(loser);
        }
        (bindings, stored)
    }

    fn restore_missing(&mut self, action: ShortcutAction) {
        let default = action.default_binding();
        if ADDED_ACTIONS.contains(&action) && self.find_conflict(action, default).is_some() {
            let fallback = std::iter::once(Key::P)
                .chain(Key::ALL.iter().copied())
                .map(|key| ShortcutBinding::new(true, true, true, key))
                .find(|&binding| self.validate_candidate(action, binding).is_ok());
            if let Some(binding) = fallback {
                self.set(action, binding);
                return;
            }
        }
        self.set(action, default);
    }

    pub fn append_preferences(&self, prefs: &mut Vec<(&'static str, String)>) {
        for action in ShortcutAction::CONFIGURABLE {
            prefs.push((action.preference_key(), self.get(action).serialize()));
        }
    }

    /// A window must not re-save unchanged bindings from an older session.
    pub(crate) fn changes_since<'a>(
        &'a self,
        submitted: &'a Self,
    ) -> impl Iterator<Item = (&'static str, String)> + 'a {
        ShortcutAction::CONFIGURABLE
            .into_iter()
            .filter(|&action| self.get(action) != submitted.get(action))
            .map(|action| (action.preference_key(), self.get(action).serialize()))
    }
}
