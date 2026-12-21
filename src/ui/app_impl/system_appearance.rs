//! Windows notifications and the low-frequency fallback for missed changes.
use crate::app::{navigation_state::ThemeMode, ImageViewerApp};
use crate::infrastructure::windows::{app_theme, device_change};
use crate::ui::theme;
use eframe::egui;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_secs(30);

fn changed_system_theme(current_dark: bool, apps_use_light_theme: Option<bool>) -> Option<bool> {
    let dark = !apps_use_light_theme?;
    (dark != current_dark).then_some(dark)
}

fn needs_poll(focused: bool, theme: ThemeMode, effects_active: bool) -> bool {
    focused && (theme == ThemeMode::System || effects_active)
}

impl ImageViewerApp {
    pub(super) fn appearance_poll_remaining(&self) -> Option<Duration> {
        needs_poll(
            self.was_focused,
            self.theme_mode,
            self.window_effects.effect.active(),
        )
        .then(|| POLL_INTERVAL.saturating_sub(self.last_system_theme_poll.elapsed()))
    }

    pub(super) fn poll_system_appearance(&mut self, ctx: &egui::Context) {
        let notified = device_change::take_system_theme_change();
        if !notified && self.appearance_poll_remaining() != Some(Duration::ZERO) {
            return;
        }
        self.last_system_theme_poll = Instant::now();
        if self.window_effects.effect.active() {
            if notified {
                theme::effects::recheck_system(ctx);
            } else {
                theme::effects::poll_system_settings(ctx);
            }
        }
        if self.theme_mode != ThemeMode::System {
            return;
        }
        if let Some(dark) = changed_system_theme(
            self.system_theme_dark,
            app_theme::read_windows_apps_use_light_theme(),
        ) {
            self.system_theme_dark = dark;
            theme::apply_system_theme_visuals(ctx, dark);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missed_system_notifications_are_checked_for_effects_in_fixed_themes() {
        for theme in [ThemeMode::System, ThemeMode::Dark, ThemeMode::WarmIvory] {
            assert!(needs_poll(true, theme, true));
            assert!(!needs_poll(false, theme, true));
            assert_eq!(needs_poll(true, theme, false), theme == ThemeMode::System);
        }
    }

    #[test]
    fn failed_system_theme_read_preserves_current_theme() {
        assert_eq!(changed_system_theme(true, None), None);
        assert_eq!(changed_system_theme(false, Some(true)), None);
        assert_eq!(changed_system_theme(true, Some(false)), None);
        assert_eq!(changed_system_theme(false, Some(false)), Some(true));
        assert_eq!(changed_system_theme(true, Some(true)), Some(false));
    }
}
