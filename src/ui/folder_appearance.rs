use crate::app::ImageViewerApp;
use crate::domain::folder_appearance::{
    FolderAppearance, FolderPreviewStyle, FolderPreviewVariant,
};
use crate::infrastructure::folder_compose::FolderComposer;
use eframe::egui;
use std::sync::Arc;

const ORIGINAL_COMPOSER: &str = "original_folder_composer";

/// Reuse the startup layers for the grid icon, including after a color change.
pub(crate) fn remember_original(ctx: &egui::Context, composer: &Arc<FolderComposer>) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::new(ORIGINAL_COMPOSER), Arc::clone(composer)));
}

/// The icon and preview workers share the active colour's layers. In-flight
/// requests can finish with their own copy of the Arc after the colour changes.
#[derive(Clone, Default)]
pub(crate) struct FolderArtwork {
    pub appearance: FolderPreviewVariant,
    pub composer: Option<Arc<FolderComposer>>,
}

pub(crate) fn artwork(ctx: &egui::Context) -> FolderArtwork {
    ctx.data(|data| data.get_temp(egui::Id::new(FolderAppearance::PREFERENCE_KEY)))
        .unwrap_or_default()
}

pub(crate) fn current(ctx: &egui::Context) -> FolderAppearance {
    artwork(ctx).appearance.color
}

pub(crate) fn remember(ctx: &egui::Context, appearance: impl Into<FolderPreviewVariant>) {
    let appearance = appearance.into();
    // Switching the style can reuse all the scaled layers of the current color.
    let previous = artwork(ctx);
    let composer = if appearance.color == FolderAppearance::Original {
        ctx.data(|data| data.get_temp(egui::Id::new(ORIGINAL_COMPOSER)))
    } else if previous.appearance.color == appearance.color && previous.composer.is_some() {
        previous.composer
    } else {
        FolderComposer::try_new().map(|base| Arc::new(base.with_appearance(appearance.color)))
    };
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new(FolderAppearance::PREFERENCE_KEY),
            FolderArtwork {
                appearance,
                composer,
            },
        )
    });
}

impl ImageViewerApp {
    pub(crate) fn folder_preview_variant(&self) -> FolderPreviewVariant {
        FolderPreviewVariant {
            color: self.folder_appearance,
            style: self.explorer_preferences.grid.folder_style,
        }
    }

    pub(crate) fn apply_folder_appearance(&mut self, ctx: &egui::Context) {
        let color_changed = current(ctx) != self.folder_appearance;
        remember(ctx, self.folder_preview_variant());
        self.cache_manager.folder_preview_requests.invalidate_all();
        self.cache_manager.folder_preview_cache.clear();
        self.cache_manager.clear_folder_preview_inflight_state();
        self.suppress_next_folder_preview_invalidation.clear();
        // A style switch only changes the grid. Keep the existing native icon.
        if color_changed {
            if let Some(composer) = artwork(ctx).composer {
                let (pixels, width, height) = composer.compose_empty();
                self.item_icon_loader
                    .set_folder_icon(ctx, &pixels, width, height);
            }
        }
        self.push_folder_icon(ctx);
        ctx.request_repaint();
    }

    /// Restore the shared native icon before applying the current pack or grid style.
    pub(crate) fn push_folder_icon(&mut self, ctx: &egui::Context) {
        if let Some(native) = self.item_icon_loader.native_folder_icon().cloned() {
            self.item_icon_loader.set_folder_texture(native.clone());
            self.cache_manager.folder_icon_texture = Some(native);
        }
        if !self.sync_pack_folder_icon(ctx)
            && self.explorer_preferences.grid.folder_style == FolderPreviewStyle::Open
        {
            if let Some(composer) = artwork(ctx).composer {
                self.item_icon_loader.set_grid_folder_icon(ctx, &composer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::navigation_state::ThemeMode;

    #[test]
    fn folder_preview_style_reuses_layers_for_the_current_color() {
        let ctx = egui::Context::default();
        let open = |color| FolderPreviewVariant {
            color,
            style: FolderPreviewStyle::Open,
        };
        let original = Arc::new(FolderComposer::try_new().unwrap());
        remember_original(&ctx, &original);
        remember(&ctx, open(FolderAppearance::Original));
        assert!(Arc::ptr_eq(&original, &artwork(&ctx).composer.unwrap()));
        let color = FolderAppearance::Custom([40, 70, 120]);
        remember(&ctx, color);
        let classic = artwork(&ctx).composer.unwrap();
        remember(&ctx, open(color));
        let current = artwork(&ctx);
        assert_eq!(current.appearance, open(color));
        assert!(Arc::ptr_eq(&classic, &current.composer.unwrap()));
        remember(&ctx, FolderAppearance::Original);
        assert!(Arc::ptr_eq(&original, &artwork(&ctx).composer.unwrap()));
    }

    #[test]
    fn folder_choice_is_independent_of_theme_changes() {
        let ctx = egui::Context::default();
        assert_eq!(current(&ctx), FolderAppearance::Original);
        for appearance in FolderAppearance::ALL {
            remember(&ctx, appearance);
            for theme in [
                ThemeMode::Light,
                ThemeMode::Dark,
                ThemeMode::DarkDeep,
                ThemeMode::GitHubDark,
                ThemeMode::SoftGraphite,
                ThemeMode::WarmIvory,
                ThemeMode::System,
            ] {
                crate::ui::theme::apply_theme_visuals(&ctx, theme);
                assert_eq!(current(&ctx), appearance);
            }
        }
        remember(&ctx, FolderAppearance::Original);
        assert_eq!(current(&ctx), FolderAppearance::Original);
    }
}
