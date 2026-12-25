use super::*;
use crate::image_viewer::loader::svg::Target;
use std::time::Instant;

#[test]
fn only_the_selected_svg_uses_the_interactive_renderer() {
    assert!(matches!(
        Target::from(LoadPriority::Urgent.decode_priority()),
        Target::Interactive
    ));
    for priority in [LoadPriority::High, LoadPriority::Normal] {
        assert!(matches!(
            Target::from(priority.decode_priority()),
            Target::Background
        ));
    }
}

#[test]
fn selecting_a_prefetched_svg_allows_one_interactive_request() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.SVG");
    let mut engine = PrefetchEngine::new(1, 2);
    assert!(engine.request(1, path.clone(), LoadPriority::High));
    assert!(!engine.request(1, path.clone(), LoadPriority::High));
    engine.set_center(1);
    assert!(engine.request(1, path.clone(), LoadPriority::Urgent));
    assert!(!engine.request(1, path, LoadPriority::Urgent));
}

fn finish_loading(app: &mut DedicatedImageViewerApp, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while app.is_current_image_pending() {
        assert!(Instant::now() < deadline);
        app.handle_prefetch_results(ctx);
        std::thread::yield_now();
    }
}

#[test]
fn failed_svg_hides_previous_image_and_retries_only_on_explicit_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.svg");
    std::fs::write(&path, b"invalid").unwrap();
    let ctx = egui::Context::default();
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut app =
        DedicatedImageViewerApp::new(ImageSequence::single(path.clone()), rx, false, None, None);
    app.texture = Some(ctx.load_texture(
        "previous",
        egui::ColorImage::filled([1, 1], egui::Color32::BLUE),
        Default::default(),
    ));
    app.texture_index = Some(1);
    app.image_resolution = Some((1, 1));
    assert!(app.request_job_if_needed(0, LoadPriority::Urgent));
    finish_loading(&mut app, &ctx);
    assert!(app.last_error.is_some());
    assert!(app.texture.is_none());
    assert!(app.texture_index.is_none());
    assert!(app.image_resolution.is_none());
    assert!(!app.request_job_if_needed(0, LoadPriority::Urgent));

    std::fs::write(
        &path,
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="3"/>"#,
    )
    .unwrap();
    app.open_requested_path(path, &ctx);
    finish_loading(&mut app, &ctx);
    assert!(app.has_current_texture());
    assert_eq!(app.image_resolution, Some((2, 3)));
    assert!(app.last_error.is_none());
}
