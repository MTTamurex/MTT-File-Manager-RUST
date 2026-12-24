use super::*;

#[test]
fn translated_age_choices_fit_the_smallest_window() {
    // rust-i18n's locale is process-wide. Keep other UI tests in their own language.
    const CHILD: &str = "MTT_CLEANUP_LOCALE_TEST";
    if std::env::var_os(CHILD).is_none() {
        let module = module_path!().split_once("::").unwrap().1;
        let name = format!("{module}::translated_age_choices_fit_the_smallest_window");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    for locale in ["en", "pt-BR", "ru", "el", "zh-CN"] {
        rust_i18n::set_locale(locale);
        let mut state = review(1);
        state.review_categories = Category::ALL.to_vec();
        let mut view = View::new(&state, vec2(400., 260.), 2.);
        for enlarged in [false, true] {
            if enlarged {
                view.enlarge_text(&state);
            }
            check_scanning(&mut view, locale, enlarged);
            check_descriptions(&mut view, locale, enlarged);
            for size in [vec2(400., 260.), vec2(720., 560.), vec2(800., 520.)] {
                view.size = size;
                for truncated in [false, true] {
                    state.scan_truncated = truncated;
                    for age in CleanupAge::ALL {
                        state.set_age_filter(age);
                        view.frame(&state, vec![]);
                        view.frame(&state, vec![]);
                        check_filter(&mut view, &state, locale, enlarged);
                    }
                }
            }
        }
    }
}

fn check_scanning(view: &mut View, locale: &str, enlarged: bool) {
    let mut state = CleanupState::new();
    state.begin_scan(0);
    state.review_categories = Category::ALL.to_vec();
    state.scan_started -= std::time::Duration::from_secs(125);
    {
        let mut progress = state.scan_progress.lock().unwrap();
        progress.category_index = Some(5);
        progress.examined = 55_000;
        progress.entries_seen = 4_000;
        progress.bytes_found = 5_000_000_000;
    }
    for size in [vec2(400., 260.), vec2(800., 520.)] {
        view.size = size;
        state.scan_progress.lock().unwrap().category_indexed = None;
        view.frame(&state, vec![]);
        view.frame(&state, vec![]);
        let initial = view.find(&t!("cleanup.cancel"));
        state.scan_progress.lock().unwrap().category_indexed = Some(100_000);
        view.frame(&state, vec![]);
        view.frame(&state, vec![]);
        let cancel = view.find(&t!("cleanup.cancel"));
        assert_eq!(cancel, initial);
        assert!(cancel.bottom() < size.y);
        let header = view.find(&t!("cleanup.title"));
        let label = t!("cleanup.scan_checked", count = 55000);
        let title = category_info(Category::ExplorerThumbnailCache).1;
        for marker in [label.as_ref(), title.as_str()] {
            assert!(
                view.output.shapes.iter().any(|s| matches!(
                    &s.shape,
                    egui::Shape::Text(text) if text.galley.text().contains(marker)
                        && s.clip_rect.contains_rect(text.visual_bounding_rect())
                        && header.bottom() < text.visual_bounding_rect().top()
                        && text.visual_bounding_rect().bottom() < cancel.top()
                )),
                "clipped {marker}: {locale}, {size:?}, enlarged={enlarged}"
            );
        }
        let details = view
            .texts()
            .find(|(text, _)| text.contains(label.as_ref()))
            .unwrap()
            .1;
        assert!(!view.click(&state, details.center()).close);
        assert!(view.click(&state, cancel.center()).close);
    }
}

fn check_descriptions(view: &mut View, locale: &str, enlarged: bool) {
    use crate::ui::components::cleanup_review_list::category_description;
    view.size = vec2(400., 260.);
    let mut state = review(2);
    state.review_categories = Category::ALL.to_vec();
    let mut items = state.selection.candidates().to_vec();
    for category in Category::ALL {
        let description = category_description(category);
        assert!(!description.is_empty() && !description.contains("cleanup.description."));
        for item in &mut items {
            item.category_id = category;
        }
        state.accept_scan_result(items.clone(), true);
        view.frame(&state, vec![]);
        view.frame(&state, vec![]);
        let name = view.find(&t!("list_view.name"));
        let size = view.find(&t!("list_view.size_col"));
        let modified = view.find(&t!("export_listing.modified"));
        assert!(name.right() < size.left() && size.right() < modified.left());
        assert!(view.find(&description).bottom() < name.top());
        for label in [description.as_ref(), "file00000.tmp"] {
            assert!(
                view.output.shapes.iter().any(|s| matches!(
                    &s.shape,
                    egui::Shape::Text(text) if text.galley.text() == label && !text.galley.elided
                        && s.clip_rect.contains_rect(text.visual_bounding_rect())
                )),
                "clipped {label}: {locale}, {category:?}, enlarged={enlarged}"
            );
        }
    }
}

fn check_filter(view: &mut View, state: &CleanupState, locale: &str, enlarged: bool) {
    let title = t!("cleanup.age_filter_title");
    let any = view.find(&t!("cleanup.age_any"));
    let day = view.find(&t!("cleanup.age_24h"));
    let week = view.find(&t!("cleanup.age_7d"));
    assert!(view.find(&title).right() < any.left() && any.right() < day.left());
    assert!(day.right() < week.left() && week.right() < view.size.x);
    for label in [title.as_ref(), "file00000.tmp"] {
        assert!(
            view.output.shapes.iter().any(|s| matches!(
                &s.shape,
                egui::Shape::Text(text) if text.galley.text() == label && !text.galley.elided
                    && s.clip_rect.contains_rect(text.visual_bounding_rect())
            )),
            "clipped {label}: {locale}, enlarged={enlarged}, {:?}, {:?}",
            view.size,
            state.age_filter()
        );
    }
    let next = if state.scan_truncated {
        view.find(&t!("cleanup.truncated_note"))
    } else {
        view.find(&t!("cleanup.categories"))
    };
    let (pos, expected) = if state.age_filter() == CleanupAge::Any {
        assert!(view.find(&t!("cleanup.age_any_label")).bottom() < next.top());
        (week.center(), CleanupAge::Week)
    } else {
        assert!(view.find(&t!("cleanup.age_filter_label")).bottom() < next.top());
        (any.center(), CleanupAge::Any)
    };
    assert_eq!(view.click(state, pos).rescan_age, Some(expected));
}

#[test]
fn resizing_while_pressing_any_age_cannot_start_a_rescan_outside_the_control() {
    let state = review(2);
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    let label = t!("cleanup.age_any");
    let pos = view.find(&label).center();
    view.pointer(&state, pos, true);
    view.size = vec2(1300., 920.);
    view.frame(&state, vec![]);
    view.frame(&state, vec![]);
    let moved = view.find(&label);
    assert!(!moved.contains(pos));
    assert_eq!(view.pointer(&state, pos, false).rescan_age, None);
    assert_eq!(
        view.click(&state, moved.center()).rescan_age,
        Some(CleanupAge::Any)
    );
}

#[test]
fn any_age_is_reachable_with_no_results_and_explains_that_it_is_temporary() {
    for size in [vec2(400., 260.), vec2(960., 720.)] {
        let mut state = review(0);
        let mut view = View::new(&state, size, 2.);
        let any = view.find(&t!("cleanup.age_any"));
        let day = view.find(&t!("cleanup.age_24h"));
        let week = view.find(&t!("cleanup.age_7d"));
        assert!(any.right() < day.left() && day.right() < week.left());
        assert!(any.left() > view.find(&t!("cleanup.age_filter_title")).right());
        let choice = view.click(&state, any.center());
        assert_eq!(choice.rescan_age, Some(CleanupAge::Any));
        assert!(!choice.confirm);

        state.set_age_filter(CleanupAge::Any);
        view.frame(&state, vec![]);
        let hint = view.find(&t!("cleanup.age_any_label"));
        assert!(hint.bottom() < view.find(&t!("cleanup.categories")).top());
        assert_eq!(view.click(&state, any.center()).rescan_age, None);
        assert_eq!(
            view.click(&state, week.center()).rescan_age,
            Some(CleanupAge::Week)
        );
    }
}

#[test]
fn a_new_category_alone_requires_explicit_selection_even_after_an_any_age_rescan() {
    let mut state = review(1);
    let mut items = state.selection.candidates().to_vec();
    items[0].category_id = Category::WindowsMinidumps;
    state.review_categories = Category::ALL.to_vec();
    state.accept_scan_result(items.clone(), false);
    assert_eq!(state.active_category, Some(Category::WindowsMinidumps));
    let mut view = View::new(&state, vec2(960., 720.), 1.);
    view.frame(&state, vec![]);
    let confirm = view.find(&t!("delete_engine.confirm_permanent"));
    assert!(!view.click(&state, confirm.center()).confirm);
    let check = view.find(&t!("list_view.name")).left_center() - vec2(16., 0.);
    view.click(&state, check).list.apply(&mut state);
    assert_eq!(state.selection.selected_count(), 1);
    assert_eq!(state.selection.selected_bytes(), 1024);
    view.frame(&state, vec![]);
    assert!(view.click(&state, confirm.center()).confirm);

    state.set_age_filter(CleanupAge::Any);
    state.begin_scan(1_000_000);
    state.review_categories = Category::ALL.to_vec();
    state.accept_scan_result(items, false);
    assert_eq!(state.selection.selected_count(), 0);
    assert_eq!(state.selection.selected_bytes(), 0);
    assert!(state.selection.selected_items().is_empty());
}
