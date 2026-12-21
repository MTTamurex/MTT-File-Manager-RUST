use super::*;

fn finish(ctx: &egui::Context, prefs: &WindowAppearance) -> ImageStatus {
    assert_eq!(apply(ctx, prefs).image, Some(ImageStatus::Loading));
    let Load::Pending(receiver) = cache(ctx).unwrap().load else {
        panic!("missing decode request")
    };
    let mut completion = crossbeam_channel::Select::new();
    completion.recv(&receiver);
    completion.ready_timeout(Duration::from_secs(5)).unwrap();
    apply(ctx, prefs).image.unwrap()
}

#[test]
fn reselecting_the_same_file_retries_in_an_already_open_viewer() {
    let viewer = egui::Context::default();
    let mut prefs = WindowAppearance::default();
    prefs.effect.kind = Effect::Transparent;
    prefs.background.source = BackgroundSource::Image;
    let mut file = tempfile::NamedTempFile::new().unwrap();
    let path = file.path().to_str().unwrap().to_owned();
    prefs.background.select_image(path.clone());
    let saved =
        |prefs: &WindowAppearance| WindowAppearance::from_preference(Some(&prefs.preference().1));
    let first = saved(&prefs);
    assert_eq!(finish(&viewer, &first), ImageStatus::Failed);

    DynamicImage::new_rgb8(32, 16)
        .write_to(&mut file, ImageFormat::Png)
        .unwrap();
    prefs.background.select_image(path.clone());
    let second = saved(&prefs);
    assert_ne!(first, second);
    assert!(matches!(
        finish(&viewer, &second),
        ImageStatus::Ready { .. }
    ));
    let Load::Ready(previous) = cache(&viewer).unwrap().load else {
        unreachable!()
    };
    prefs.background.select_image(path);
    assert!(matches!(
        finish(&viewer, &saved(&prefs)),
        ImageStatus::Ready { .. }
    ));
    let Load::Ready(current) = cache(&viewer).unwrap().load else {
        unreachable!()
    };
    assert!(!Arc::ptr_eq(&previous, &current));
}

#[test]
fn rapid_changes_wait_for_the_previous_worker_and_decode_only_the_last_selection() {
    let ctx = egui::Context::default();
    let mut prefs = test_image(&ctx);
    let (sender, receiver) = bounded(1);
    let old = Cache {
        path: prefs.background.path.as_str().into(),
        revision: prefs.background.revision,
        load: Load::Pending(receiver),
    };
    ctx.data_mut(|data| {
        data.insert_temp(cache_id(), old);
        data.insert_temp(cache_id(), Decoding);
    });
    prefs.background.source = BackgroundSource::System;
    assert!(apply(&ctx, &prefs).image.is_none());
    prefs.background.source = BackgroundSource::Image;
    for path in ["first.png", "second.png"] {
        prefs.background.select_image(path.into());
        let waiting = apply(&ctx, &prefs);
        assert_eq!(waiting.image, Some(ImageStatus::Loading));
        assert_eq!(waiting.composition().kind, Effect::Off);
        assert!(cache(&ctx).is_none());
    }
    assert!(sender.send(Err(decode::Failure::Unavailable)).is_err());
    ctx.data_mut(|data| data.remove::<Decoding>(cache_id()));

    let mut file = tempfile::NamedTempFile::new().unwrap();
    DynamicImage::new_rgb8(16, 8)
        .write_to(&mut file, ImageFormat::Png)
        .unwrap();
    prefs
        .background
        .select_image(file.path().to_str().unwrap().into());
    assert!(matches!(finish(&ctx, &prefs), ImageStatus::Ready { .. }));
    assert!(cache(&ctx).unwrap().matches(&prefs.background));
}

#[test]
fn replacing_the_image_at_zero_intensity_releases_only_the_old_selection() {
    let ctx = egui::Context::default();
    let mut prefs = test_image(&ctx);
    prefs.effect.intensity = 0;
    prefs.background.select_image("new.png".into());
    assert_eq!(apply(&ctx, &prefs).image, Some(ImageStatus::Empty));
    assert!(cache(&ctx).is_none());
    assert!(ctx.data(|data| data.get_temp::<Decoding>(cache_id()).is_none()));
}

#[test]
fn windows_settings_block_both_cached_images_and_new_decodes() {
    let ctx = egui::Context::default();
    let mut prefs = test_image(&ctx);
    let blocked = Applied {
        requested: prefs.effect,
        dark: ctx.global_style().visuals.dark_mode,
        image: Some(ImageStatus::Empty),
        issue: Some(effects::Unavailable::WindowsSettings),
        ..Default::default()
    };
    ctx.data_mut(|data| data.insert_temp(ViewportId::ROOT.0, blocked));
    for _ in 0..2 {
        assert!(!effects::sync_root(
            &ctx,
            None,
            &prefs,
            None,
            effects::TitleBar::Native
        ));
        assert!(cache(&ctx).is_none());
        assert_eq!(image_status(&ctx), Some(ImageStatus::Empty));
        assert_eq!(effects::issue(&ctx, prefs.effect.kind), blocked.issue);
        prefs.background.select_image("new.png".into());
    }
}

#[test]
fn file_and_resolution_limits_report_size_separately_from_invalid_data() {
    let ctx = egui::Context::default();
    let mut prefs = WindowAppearance::default();
    prefs.effect.kind = Effect::Acrylic;
    prefs.background.source = BackgroundSource::Image;
    let oversized = tempfile::NamedTempFile::new().unwrap();
    oversized.as_file().set_len((64 << 20) + 1).unwrap();
    let mut wide = tempfile::NamedTempFile::new().unwrap();
    DynamicImage::new_rgb8(16_385, 1)
        .write_to(&mut wide, ImageFormat::Png)
        .unwrap();
    for file in [&oversized, &wide] {
        prefs
            .background
            .select_image(file.path().to_str().unwrap().into());
        assert_eq!(finish(&ctx, &prefs), ImageStatus::TooLarge);
        assert!(!effects::root(&ctx).active());
        assert!(tray_image(&ctx).is_none());
    }
}

#[test]
fn unavailable_images_paint_a_solid_theme_background_even_on_alpha_surfaces() {
    let ctx = egui::Context::default();
    for mode in [ThemeMode::WarmIvory, ThemeMode::GitHubDark] {
        theme::apply_theme_visuals(&ctx, mode);
        let fill = render::base(&ctx);
        for status in [
            ImageStatus::Empty,
            ImageStatus::Loading,
            ImageStatus::Failed,
            ImageStatus::TooLarge,
        ] {
            let applied = Applied {
                requested: WindowEffects {
                    kind: Effect::Glass,
                    intensity: 100,
                },
                image: Some(status),
                ..Default::default()
            };
            ctx.data_mut(|data| data.insert_temp(ViewportId::ROOT.0, applied));
            let output = ctx.run_ui(egui::RawInput::default(), |ui| effects::paint_backdrop(ui));
            assert_eq!(output.shapes.len(), 1);
            assert!(matches!(&output.shapes[0].shape, Shape::Rect(rect)
                if rect.fill == fill && rect.fill.is_opaque()));
        }
    }
}
