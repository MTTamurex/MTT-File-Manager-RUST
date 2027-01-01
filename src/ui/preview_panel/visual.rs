//! Chooses what the preview area shows for the selected item (content
//! preview, animated GIF, video player, play launcher or thumbnail)
//! and draws it in the shared preview frame. Folders show no preview.

use super::actions::PreviewPanelAction;
use super::content_preview::ContentKind;
use super::image_preview::{
    render_centered_preview, render_gif_preview, render_texture_with_overlay,
};
use super::inspector::preview_frame;
use super::video_preview::{render_media_launcher, render_video_preview};
use crate::domain::file_entry::FileEntry;
use crate::ui::components::media_preview::GifPlayer;
use crate::ui::components::settings_ui::SettingsIcon;
use crate::ui::components::MediaPreview;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;

pub(super) enum Visual<'a> {
    Content(ContentKind),
    Gif(&'a mut GifPlayer, Option<egui::TextureHandle>),
    Player(&'a mut MediaPreview, Option<egui::TextureHandle>),
    Launcher(Option<egui::TextureHandle>),
    Thumbnail(egui::TextureHandle),
}

pub(super) struct Inputs<'a> {
    pub content: Option<ContentKind>,
    pub gif: Option<&'a mut GifPlayer>,
    pub media_preview: Option<&'a mut MediaPreview>,
    pub is_playable: bool,
    /// Thumbnail of a media file, already filtered by the thumbnail settings.
    pub thumbnail: Option<egui::TextureHandle>,
}

/// A TS placeholder gives way to cached pixels without enabling playback.
pub(super) fn choose(inputs: Inputs<'_>) -> Option<Visual<'_>> {
    if let Some(kind) = inputs.content {
        if matches!(kind, ContentKind::Loading | ContentKind::Unavailable) {
            if let Some(texture) = inputs.thumbnail {
                return Some(Visual::Thumbnail(texture));
            }
        }
        return Some(Visual::Content(kind));
    }
    let texture = inputs.thumbnail;
    if let Some(gif) = inputs.gif {
        return Some(Visual::Gif(gif, texture));
    }
    if let Some(preview) = inputs.media_preview {
        if inputs.is_playable {
            return Some(Visual::Player(preview, texture));
        }
    } else if inputs.is_playable {
        return Some(Visual::Launcher(texture));
    }
    texture.map(Visual::Thumbnail)
}

/// Draws `visual`; `regenerate` puts the thumbnail refresh button in its title row.
pub(super) fn render(
    ui: &mut egui::Ui,
    file: &FileEntry,
    visual: Visual<'_>,
    svg_manager: &mut SvgIconManager,
    frame: Option<&eframe::Frame>,
    is_owner: bool,
    regenerate: bool,
) -> Option<PreviewPanelAction> {
    if let Visual::Content(kind) = visual {
        return super::content_preview::render(ui, file, kind, svg_manager, regenerate);
    }
    let title = rust_i18n::t!("inspector.preview");
    let paused_video = is_owner
        && matches!(&visual, Visual::Player(MediaPreview::Video(player), _)
            if player.shows_paused_video(&file.path))
        && crate::ui::media_previews::thumbnails_enabled(ui.ctx());
    let (title_action, body_action) = preview_frame::show(
        ui,
        SettingsIcon::Eye,
        &title,
        |ui| {
            if regenerate {
                preview_frame::regenerate_button(ui, &file.path, paused_video)
            } else {
                None
            }
        },
        |ui| {
            let mut action = None;
            render_centered_preview(ui, |ui| match visual {
                Visual::Gif(gif, texture) => {
                    render_gif_preview(ui, file, gif, texture.as_ref(), svg_manager);
                }
                Visual::Player(preview, texture) => {
                    action = render_video_preview(
                        ui,
                        file,
                        preview,
                        svg_manager,
                        frame,
                        is_owner,
                        texture.as_ref(),
                    );
                }
                Visual::Launcher(texture) => {
                    action = render_media_launcher(ui, file, svg_manager, texture.as_ref());
                }
                Visual::Thumbnail(texture) => {
                    action = render_texture_with_overlay(ui, file, &texture, svg_manager);
                }
                Visual::Content(_) => {}
            });
            action
        },
    );
    body_action.or(title_action)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs<'a>() -> Inputs<'a> {
        Inputs {
            content: None,
            gif: None,
            media_preview: None,
            is_playable: false,
            thumbnail: None,
        }
    }

    #[test]
    fn playable_media_always_gets_a_launcher_and_other_files_get_nothing() {
        let visual = choose(Inputs {
            is_playable: true,
            ..inputs()
        });
        assert!(matches!(visual, Some(Visual::Launcher(None))));

        assert!(choose(inputs()).is_none());
    }

    #[test]
    fn cached_ts_image_replaces_only_placeholders_and_never_enables_playback() {
        let ctx = egui::Context::default();
        let tex = ctx.load_texture(
            "thumbnail",
            egui::ColorImage::filled([2, 2], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        for kind in [ContentKind::Loading, ContentKind::Unavailable] {
            let visual = choose(Inputs {
                content: Some(kind),
                thumbnail: Some(tex.clone()),
                is_playable: true,
                ..inputs()
            });
            assert!(matches!(visual, Some(Visual::Thumbnail(t)) if t.id() == tex.id()));
            assert!(matches!(
                choose(Inputs {
                    content: Some(kind),
                    ..inputs()
                }),
                Some(Visual::Content(_))
            ));
        }
        let text = choose(Inputs {
            content: Some(ContentKind::Text),
            thumbnail: Some(tex.clone()),
            ..inputs()
        });
        assert!(matches!(text, Some(Visual::Content(ContentKind::Text))));
        let video = choose(Inputs {
            is_playable: true,
            thumbnail: Some(tex.clone()),
            ..inputs()
        });
        assert!(matches!(video, Some(Visual::Launcher(Some(t))) if t.id() == tex.id()));
    }
}
