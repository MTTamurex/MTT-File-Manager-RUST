use super::*;
use crate::app::navigation_state::ThemeMode;
use crate::domain::window_effects::{WindowBackground, WindowEffects};
use crate::ui::theme::{self, effects};
use egui::{pos2, vec2, Color32, Pos2, Rect, Shape, ViewportId};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use std::time::Duration;

mod loading;

pub(in crate::ui::theme::effects) fn test_image(ctx: &egui::Context) -> WindowAppearance {
    // A transparent centre separates saturated edges. The invisible green
    // must never tint a visible region, even after downsampling and blur.
    let pixels = RgbaImage::from_fn(128, 64, |x, _| match x {
        0..48 => Rgba([255, 0, 0, 255]),
        48..80 => Rgba([0, 255, 0, 0]),
        _ => Rgba([0, 0, 255, 255]),
    });
    let decoded = decode::prepare(DynamicImage::ImageRgba8(pixels), 1024);
    let entry = Cache {
        path: "image.png".into(),
        revision: 0,
        load: Load::Ready(Arc::new(Textures::upload(ctx, decoded))),
    };
    let prefs = WindowAppearance {
        effect: WindowEffects {
            kind: Effect::Transparent,
            intensity: 100,
        },
        background: WindowBackground {
            source: BackgroundSource::Image,
            path: entry.path.to_string(),
            revision: entry.revision,
            fit: ImageFit::Stretch,
            blur: 0,
        },
    };
    ctx.data_mut(|data| data.insert_temp(cache_id(), entry));
    prefs
}

fn apply(ctx: &egui::Context, prefs: &WindowAppearance) -> Applied {
    let applied = Applied {
        requested: prefs.effect,
        image: selection(ctx, prefs).map(|bg| prepare(ctx, bg, prefs.effect.intensity)),
        maximized_tabs: true,
        ..Default::default()
    };
    ctx.data_mut(|data| data.insert_temp(ViewportId::ROOT.0, applied));
    applied
}

#[test]
fn file_loading_handles_all_picker_formats_and_bounds_textures() {
    let ctx = egui::Context::default();
    for format in [
        ImageFormat::Jpeg,
        ImageFormat::Png,
        ImageFormat::WebP,
        ImageFormat::Bmp,
    ] {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let image = DynamicImage::new_rgb8(80, 40);
        image.write_to(&mut file, format).unwrap();
        let path = file.path().to_str().unwrap();
        let decoded = decode::load(path, 32).unwrap();
        assert_eq!(decoded.sharp.size, [32, 16]);
        assert!(decoded
            .blurred
            .iter()
            .all(|img| img.width() <= 32 && img.height() <= 16));
        let Load::Pending(receiver) = start(&ctx, path.into()) else {
            panic!("background worker did not start");
        };
        let loaded = receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(loaded.sharp.size, [80, 40]);
    }
}

#[test]
fn invalid_or_missing_images_never_fall_through_to_native_materials() {
    let ctx = egui::Context::default();
    let mut prefs = test_image(&ctx);
    prefs.effect.kind = Effect::Acrylic;
    prefs.background.path.clear();
    let empty = apply(&ctx, &prefs);
    assert_eq!(empty.image, Some(ImageStatus::Empty));
    assert!(!empty.effective().active());
    assert!(cache(&ctx).is_none());
    let file = tempfile::NamedTempFile::new().unwrap();
    assert!(matches!(
        decode::load(file.path().to_str().unwrap(), 32),
        Err(decode::Failure::Unavailable)
    ));
    prefs.background.path = "missing.png".into();
    let (sender, receiver) = bounded(1);
    let entry = Cache {
        path: prefs.background.path.as_str().into(),
        revision: prefs.background.revision,
        load: Load::Pending(receiver),
    };
    ctx.data_mut(|data| data.insert_temp(cache_id(), entry));
    let pending = apply(&ctx, &prefs);
    assert_eq!(pending.image, Some(ImageStatus::Loading));
    sender.send(Err(decode::Failure::Unavailable)).unwrap();
    let failed = apply(&ctx, &prefs);
    assert_eq!(failed.image, Some(ImageStatus::Failed));
    for applied in [empty, pending, failed] {
        assert_eq!(applied.composition().kind, Effect::Off);
        assert!(!applied.composition().hide_caption);
        assert!(!applied.effective().active());
        assert_eq!(applied.requested, prefs.effect);
    }
    assert_eq!(apply(&ctx, &prefs).image, Some(ImageStatus::Failed));
    release(&ctx);
    assert!(cache(&ctx).is_none());
}

#[test]
fn changing_source_cancels_pending_uploads_and_releases_textures() {
    let ctx = egui::Context::default();
    let mut prefs = test_image(&ctx);
    let Load::Ready(textures) = cache(&ctx).unwrap().load else {
        unreachable!()
    };
    let texture = Arc::downgrade(&textures);
    drop(textures);
    prefs.effect.intensity = 0;
    assert!(!apply(&ctx, &prefs).effective().active());
    assert!(texture.upgrade().is_some());
    prefs.effect.intensity = 50;
    assert!(apply(&ctx, &prefs).effective().active());
    prefs.background.source = BackgroundSource::System;
    assert_eq!(apply(&ctx, &prefs).image, None);
    assert!(texture.upgrade().is_none());
    let (sender, receiver) = bounded(1);
    let entry = Cache {
        path: prefs.background.path.as_str().into(),
        revision: prefs.background.revision,
        load: Load::Pending(receiver),
    };
    ctx.data_mut(|data| data.insert_temp(cache_id(), entry));
    assert_eq!(apply(&ctx, &prefs).image, None);
    assert!(sender.send(Err(decode::Failure::Unavailable)).is_err());
}

#[test]
fn internal_composition_does_not_require_a_transparent_swapchain() {
    let ctx = egui::Context::default();
    let mut prefs = test_image(&ctx);
    prefs.effect.kind = Effect::Acrylic;
    let active = effects::sync_root(&ctx, None, &prefs, None, effects::TitleBar::Native);
    let issue = effects::issue(&ctx, prefs.effect.kind);
    assert_eq!(
        issue,
        (!active).then_some(effects::Unavailable::WindowsSettings)
    );
    assert_eq!(
        state(&ctx, ViewportId::ROOT).composition().kind,
        Effect::Off
    );
    prefs.background.source = BackgroundSource::System;
    assert!(!effects::sync_root(
        &ctx,
        None,
        &prefs,
        None,
        effects::TitleBar::Native
    ));
    assert_eq!(
        effects::issue(&ctx, prefs.effect.kind),
        Some(effects::Unavailable::Renderer)
    );
}

#[test]
fn properties_share_the_root_texture_but_floating_tabs_have_no_picture() {
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let prefs = test_image(&ctx);
    let root = apply(&ctx, &prefs);
    let properties = ViewportId::from_hash_of("properties");
    let tab = ViewportId::from_hash_of("tab");
    let mut input = egui::RawInput::default();
    input.viewports.insert(properties, Default::default());
    input.viewports.insert(tab, Default::default());
    let main = ctx.run_ui(input.clone(), |ui| {
        ctx.show_viewport_deferred(properties, Default::default(), |_, _| {});
        ctx.show_viewport_deferred(tab, Default::default(), |_, _| {});
        effects::paint_backdrop(ui);
    });
    input.viewport_id = properties;
    let child = ctx.run_ui(input.clone(), |ui| {
        effects::sync_properties(&ctx, effects::HWND::default());
        effects::paint_backdrop(ui);
    });
    assert_eq!(state(&ctx, properties).image, root.image);
    assert_eq!(state(&ctx, properties).composition().kind, Effect::Off);
    assert_eq!(
        child.shapes[1].shape.texture_id(),
        main.shapes[1].shape.texture_id()
    );
    assert!(child.textures_delta.set.is_empty());
    input.viewport_id = tab;
    let floating = ctx.run_ui(input, |ui| effects::paint_backdrop(ui));
    assert!(floating.shapes.is_empty());
}

#[test]
fn translucent_blur_levels_use_one_opaque_theme_colour_at_each_slider_step() {
    let img = Arc::new(ColorImage::filled([1, 1], Color32::from_white_alpha(128)));
    for base in [Color32::BLACK, Color32::GRAY, Color32::WHITE] {
        let upper = over_theme(&img, Some(base))[(0, 0)];
        let lower = base.blend(img[(0, 0)]);
        assert!(upper.is_opaque());
        for mix in [0., 0.25, 0.5, 0.75, 1.] {
            let mixed = lower.blend(upper.gamma_multiply(mix));
            assert!(mixed.r().abs_diff(lower.r()) <= 1);
        }
    }
}

#[test]
fn custom_image_is_opaque_behind_every_palette_and_does_not_change_the_foreground() {
    let ctx = egui::Context::default();
    let mut prefs = test_image(&ctx);
    let mut mica = Color32::TRANSPARENT;
    for mode in [
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
        ThemeMode::System,
    ] {
        theme::apply_theme_visuals(&ctx, mode);
        let original = theme::text_color(&ctx);
        for kind in [
            Effect::Transparent,
            Effect::Acrylic,
            Effect::Glass,
            Effect::Mica,
            Effect::MicaAlt,
        ] {
            prefs.effect.kind = kind;
            let applied = apply(&ctx, &prefs);
            assert_eq!(applied.effective().kind, kind);
            assert_eq!(applied.composition().kind, Effect::Off);
            assert!(!applied.composition().hide_caption);
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                effects::paint_backdrop(ui);
                assert!(!effects::bar(&ctx, Color32::GRAY).is_opaque());
                assert_eq!(theme::text_color(&ctx), original);
            });
            assert!(matches!(&output.shapes[0].shape, Shape::Rect(rect) if rect.fill.is_opaque()));
            let mut tray = tray_image(&ctx).unwrap();
            let pixels = tray.pixels(32, 16);
            assert!(pixels.iter().all(Color32::is_opaque));
            assert!(pixels[2].r() > pixels[2].b());
            assert!(pixels[29].b() > pixels[29].r());
            match kind {
                Effect::Transparent => {
                    assert_eq!(pixels[2], Color32::RED);
                    assert_eq!(pixels[29], Color32::BLUE);
                    assert_eq!(
                        pixels[16],
                        theme::palette::background(&ctx, ctx.global_style().visuals.panel_fill)
                    );
                }
                Effect::Mica => mica = pixels[2],
                Effect::MicaAlt => assert!(pixels[2].r() > mica.r() || pixels[2].g() < mica.g()),
                _ => {}
            }
        }
    }
}

#[test]
fn fill_crops_fit_centres_and_stretch_uses_every_pixel_without_reuploading() {
    let ctx = egui::Context::default();
    let mut prefs = test_image(&ctx);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(200., 200.));
    let mut id = None;
    for (fit, dest, uv) in [
        (ImageFit::Fill, screen.min, pos2(0.25, 0.)),
        (ImageFit::Fit, pos2(0., 50.), Pos2::ZERO),
        (ImageFit::Stretch, screen.min, Pos2::ZERO),
    ] {
        prefs.background.fit = fit;
        apply(&ctx, &prefs);
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let frame = ctx.run_ui(input, |ui| effects::paint_backdrop(ui));
        let Shape::Mesh(mesh) = &frame.shapes[1].shape else {
            panic!("image missing")
        };
        assert_eq!(mesh.vertices[0].pos, dest);
        assert_eq!(mesh.vertices[0].uv, uv);
        assert_eq!(*id.get_or_insert(mesh.texture_id), mesh.texture_id);
        if fit != ImageFit::Fill {
            assert!(frame.textures_delta.set.is_empty());
        }
    }
}

#[test]
fn blur_reuses_textures_and_ignores_rgb_in_invisible_pixels() {
    let ctx = egui::Context::default();
    let mut prefs = test_image(&ctx);
    let Load::Ready(textures) = cache(&ctx).unwrap().load else {
        unreachable!()
    };
    for level in &textures.levels {
        assert!(level.preview.pixels.iter().all(|p| p.g() == 0));
    }
    for blur in [0, 1, 25, 50, 99, 100] {
        prefs.background.blur = blur;
        apply(&ctx, &prefs);
        let frame = ctx.run_ui(egui::RawInput::default(), |ui| effects::paint_backdrop(ui));
        let meshes: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Mesh(mesh) => Some(mesh.texture_id),
                _ => None,
            })
            .collect();
        if blur == 0 {
            assert_eq!(meshes, [textures.levels[0].texture.id()]);
        } else {
            assert!(frame.textures_delta.set.is_empty());
            if blur == 100 {
                assert_eq!(meshes, [textures.levels.last().unwrap().texture.id()]);
            } else {
                assert_eq!(meshes.len(), 2);
            }
        }
    }
}
