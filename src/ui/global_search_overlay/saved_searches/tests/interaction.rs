use super::*;
use crate::app::global_search_state::{GlobalSearchCategory, GlobalSearchSortMode};
use crate::app::navigation_state::ThemeMode;
use crate::domain::icon_pack::{IconPack, IconStyle};
use crate::workers::global_search_worker::SearchEngine;
use egui::{pos2, vec2, Context, Event, Key, Modifiers, Pos2, RawInput, Rect};

fn input(size: egui::Vec2, events: Vec<Event>) -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    }
}

fn key(key: Key) -> Event {
    Event::Key {
        key,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
        physical_key: None,
    }
}

fn click(position: Pos2, pressed: bool) -> Vec<Event> {
    vec![
        Event::PointerMoved(position),
        Event::PointerButton {
            pos: position,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        },
    ]
}

fn text_rect(output: &egui::FullOutput, value: &str) -> Option<Rect> {
    output.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.text() == value => Some(s.shape.visual_bounding_rect()),
        _ => None,
    })
}

fn entries(search: &mut GlobalSearchState, count: usize) {
    search.saved.entries = (0..count)
        .map(|n| Entry {
            id: n as i64 + 1,
            name: format!("Search {n}"),
            search: Some(SavedSearch::capture(search)),
        })
        .collect();
}

fn frame(
    ctx: &Context,
    search: &mut GlobalSearchState,
    size: egui::Vec2,
    events: Vec<Event>,
) -> (egui::FullOutput, Option<Command>) {
    let mut action = None;
    let output = ctx.run_ui(input(size, events), |ui| {
        ui.horizontal(|ui| {
            controls::header(ui, search);
        });
        let width = save_width(ui, size.x - 120.0);
        let rect = Rect::from_min_size(pos2(size.x - width - 108.0, 56.0), vec2(width, 38.0));
        controls::save(ui, search, &Tags::default(), rect);
        action = popup(ctx, search, &Tags::default());
    });
    (output, action)
}

#[test]
fn popover_selects_the_suggestion_and_cancel_keeps_the_current_search() {
    let ctx = settings_ui::context_with_icon_font();
    let (mut search, requests) = state();
    search.query = "  école  ".into();
    search.category = GlobalSearchCategory::Documents;
    search.min_size_mb = Some(1024);
    search.select_single_result(3);
    let before = SavedSearch::capture(&search);
    search.saved.popup = Some(SavedPopup::Save);
    search.saved.focus = true;
    search.saved.name = form::suggestion(&search.query);
    assert_eq!(search.saved.name, "École");
    assert_eq!(form::suggestion(&"字".repeat(100)).chars().count(), 80);
    let size = vec2(820.0, 540.0);
    for _ in 0..3 {
        assert_eq!(frame(&ctx, &mut search, size, vec![]).1, None);
    }
    let (output, _) = frame(&ctx, &mut search, size, vec![Event::Text("New".into())]);
    assert_eq!(search.saved.name, "New");
    let cancel = text_rect(&output, &t!("tabs.save_group_cancel"))
        .unwrap()
        .center();
    frame(&ctx, &mut search, size, click(cancel, true));
    assert_eq!(
        frame(&ctx, &mut search, size, click(cancel, false)).1,
        Some(Command::Back)
    );
    back(&ctx, &mut search);
    assert!(search.saved.popup.is_none());
    assert_eq!(SavedSearch::capture(&search), before);
    assert_eq!(search.selected_index, Some(3));
    assert!(requests.try_recv().is_err());
}

#[test]
fn long_unicode_queries_keep_the_full_criteria_when_the_row_is_shortened() {
    let ctx = settings_ui::context_with_icon_font();
    let (mut search, requests) = state();
    search.engine = SearchEngine::Everything;
    search.query = format!("{}end", "字".repeat(2_000));
    let saved = SavedSearch::capture(&search);
    let description = summary::description(&saved, &Tags::default());
    assert!(description.contains("字字"));
    assert!(description.len() < 1024);
    search.saved.popup = Some(SavedPopup::Save);
    let size = vec2(800.0, 520.0);
    frame(&ctx, &mut search, size, vec![]);
    assert_eq!(search.saved.form_chips[2], saved.query);
    back(&ctx, &mut search);
    assert!(search.saved.form_chips.is_empty());
    search.query = "next".into();
    search.saved.popup = Some(SavedPopup::Save);
    frame(&ctx, &mut search, size, vec![]);
    assert_eq!(search.saved.form_chips[2], "next");
    assert!(requests.try_recv().is_err());
}

#[test]
fn large_menu_virtualizes_and_keyboard_can_run_the_last_row() {
    let ctx = settings_ui::context_with_icon_font();
    let (mut search, requests) = state();
    entries(&mut search, 2_000);
    search.saved.popup = Some(SavedPopup::Menu);
    search.saved.focus = true;
    let size = vec2(800.0, 520.0);
    for _ in 0..3 {
        frame(&ctx, &mut search, size, vec![]);
    }
    let (output, _) = frame(&ctx, &mut search, size, vec![]);
    assert!(text_rect(&output, "Search 0").is_some());
    assert!(text_rect(&output, "Search 100").is_none());
    assert!(output.shapes.len() < 250);
    for (key_code, target) in [
        (Key::PageDown, 7),
        (Key::PageDown, 14),
        (Key::PageUp, 7),
        (Key::Home, 0),
    ] {
        frame(&ctx, &mut search, size, vec![key(key_code)]);
        let (output, _) = frame(&ctx, &mut search, size, vec![]);
        assert_eq!(search.saved.cursor, target);
        let row = text_rect(&output, &format!("Search {target}")).unwrap();
        let popup = ctx
            .read_response(anchor_id(SavedPopup::Menu).with("popup"))
            .unwrap();
        assert!(popup.rect.contains_rect(row));
    }
    frame(&ctx, &mut search, size, vec![key(Key::End)]);
    let (output, _) = frame(&ctx, &mut search, size, vec![]);
    let last = text_rect(&output, "Search 1999").unwrap();
    frame(&ctx, &mut search, size, vec![key(Key::ArrowUp)]);
    let (output, _) = frame(&ctx, &mut search, size, vec![]);
    assert_eq!(text_rect(&output, "Search 1999"), Some(last));
    frame(&ctx, &mut search, size, vec![key(Key::ArrowDown)]);
    assert_eq!(
        frame(&ctx, &mut search, size, vec![key(Key::Enter)]).1,
        Some(Command::Run(1999))
    );
    assert!(requests.try_recv().is_err());
}

#[test]
fn popups_grow_to_fit_async_feedback_and_newly_loaded_rows() {
    let ctx = settings_ui::context_with_icon_font();
    let (mut search, _) = state();
    let size = vec2(800.0, 560.0);
    search.saved.name = "Files".into();
    for kind in [SavedPopup::Save, SavedPopup::Menu] {
        let bounds = || {
            ctx.read_response(anchor_id(kind).with("popup"))
                .unwrap()
                .rect
        };
        search.saved.popup = Some(kind);
        search.saved.status = None;
        for _ in 0..3 {
            frame(&ctx, &mut search, size, vec![]);
        }
        let before = bounds();
        let target = match kind {
            SavedPopup::Save => {
                search.saved.status = Some(Status::Duplicate);
                t!("tabs.save_group_save").into_owned()
            }
            SavedPopup::Menu => {
                entries(&mut search, 30);
                "Search 6".to_owned()
            }
        };
        for _ in 0..3 {
            frame(&ctx, &mut search, size, vec![]);
        }
        let (output, _) = frame(&ctx, &mut search, size, vec![]);
        assert!(bounds().height() > before.height());
        let text = text_rect(&output, &target).unwrap();
        assert!(
            bounds().contains_rect(text),
            "{kind:?}: {:?} {text:?}",
            bounds()
        );
    }
}

#[test]
fn both_lists_activate_the_same_entry_and_view_all_targets_the_header_menu() {
    let (mut search, requests) = state();
    entries(&mut search, 6);
    search.query.clear();
    for (full, value, expected) in [
        (false, "Search 1", Command::Run(1)),
        (true, "Search 1", Command::Run(1)),
        (false, &t!("search.saved_view_all"), Command::ViewAll),
    ] {
        let ctx = settings_ui::context_with_icon_font();
        let mut action = None;
        let size = vec2(550.0, 400.0);
        let mut render = |ui: &mut egui::Ui| {
            action = if full {
                menu::render(ui, &mut search.saved, &Tags::default(), 350.0)
            } else {
                list::quick_access(ui, &search, &Tags::default(), ui.max_rect())
            };
        };
        let output = ctx.run_ui(input(size, vec![]), &mut render);
        if !full {
            assert!(text_rect(&output, &t!("search.state_start_title")).is_some());
            assert!(text_rect(&output, "Search 3").is_none());
        }
        let point = text_rect(&output, value).unwrap().center();
        for pressed in [true, false] {
            let _ = ctx.run_ui(input(size, click(point, pressed)), &mut render);
        }
        assert_eq!(action, Some(expected));
    }
    assert!(requests.try_recv().is_err());
}

#[test]
fn sizes_the_popups_to_the_anchor_and_viewport_across_themes_and_icon_packs() {
    let (mut search, _) = state();
    entries(&mut search, 12);
    search.saved.entries[0].name = "Long name ".repeat(8);
    search.saved.entries[0].search.as_mut().unwrap().query = "long ".repeat(200);
    search.saved.name = "File".into();
    for (theme, pack) in [
        (ThemeMode::SoftGraphite, IconPack::Lucide),
        (ThemeMode::GitHubDark, IconPack::Windows),
        (ThemeMode::Dark, IconPack::Phosphor),
        (ThemeMode::Light, IconPack::Tabler),
        (ThemeMode::DarkDeep, IconPack::Solar),
        (ThemeMode::WarmIvory, IconPack::Fluent),
    ] {
        let ctx = Context::default();
        ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
        theme::apply_theme_visuals(&ctx, theme);
        crate::ui::icon_pack::remember(
            &ctx,
            IconStyle {
                pack,
                ..Default::default()
            },
            Default::default(),
        );
        for kind in [SavedPopup::Save, SavedPopup::Menu] {
            search.saved.popup = Some(kind);
            search.saved.focus = true;
            for (size, scale) in [
                (vec2(850.0, 610.0), 1.0),
                (vec2(440.0, 340.0), 1.25),
                (vec2(720.0, 500.0), 2.0),
            ] {
                ctx.set_pixels_per_point(scale);
                for _ in 0..6 {
                    frame(&ctx, &mut search, size, vec![]);
                }
                assert_eq!(ctx.pixels_per_point(), scale);
                let button = ctx.read_response(anchor_id(kind)).unwrap().rect;
                let popup = ctx
                    .read_response(anchor_id(kind).with("popup"))
                    .unwrap()
                    .rect;
                assert!(
                    (popup.top() - button.bottom() - 6.0).abs() < 1.0,
                    "{kind:?} {popup:?} {button:?} {size:?} {scale}"
                );
                assert!(
                    popup.bottom() <= size.y && popup.right() <= size.x,
                    "{kind:?} {popup:?}"
                );
                if kind == SavedPopup::Save {
                    assert!(
                        (popup.right() - button.right()).abs() < 1.0,
                        "{kind:?} {popup:?} {button:?} {size:?} {scale}"
                    );
                    assert!(popup.height() < 250.0, "{popup:?}");
                } else {
                    assert!((popup.left() - button.left()).abs() < 1.0);
                }
            }
        }
    }
}

#[test]
fn criteria_and_validation_follow_the_saved_definition() {
    let (mut search, _) = state();
    let tags = Tags::default();
    assert!(controls::can_save(&search, &tags));
    search.engine = SearchEngine::Everything;
    search.category = GlobalSearchCategory::Videos;
    search.min_size_mb = Some(1024);
    search.max_size_mb = Some(1500);
    search.drive_filter = 'D'.into();
    search.search_mode = SearchMode::Regex;
    search.sort_mode = GlobalSearchSortMode::Name;
    search.sort_descending = true;
    let saved = SavedSearch::capture(&search);
    let parts = summary::criteria(&saved, &tags);
    assert_eq!(
        &parts[..3],
        &["Everything", &t!("search.category_videos"), "file"]
    );
    assert!(parts.contains(&t!("search.saved_regex").into_owned()));
    assert!(parts.contains(&t!("search.saved_min_gb", value = 1).into_owned()));
    assert!(parts.contains(&t!("search.chip_max_size", value = 1500).into_owned()));
    assert!(parts.contains(&t!("search.chip_drive", value = "D:").into_owned()));
    assert!(parts
        .last()
        .unwrap()
        .ends_with(t!("search.sort_descending").as_ref()));
    search.max_size_mb = Some(12);
    assert!(!controls::can_save(&search, &tags));
    search.reset_advanced_filters();
    search.tag_filter = GlobalSearchTagFilter::Selected(vec![99]);
    assert!(!controls::can_save(&search, &tags));
    search.reset_advanced_filters();
    search.created_after_text = "12/".into();
    assert!(!controls::can_save(&search, &tags));
    search.reset_advanced_filters();
    search.created_before_text = "31/02/2025".into();
    assert!(!controls::can_save(&search, &tags));
    search.reset_advanced_filters();
    search.regex_error = Some(RegexSearchError::InvalidPattern);
    assert!(!controls::can_save(&search, &tags));
    search.regex_error = None;
    search.query.clear();
    search.drive_filter = 'D'.into();
    assert!(!controls::can_save(&search, &tags));
    assert_eq!(parts, summary::criteria(&saved, &tags));
}
