use super::*;
use crate::app::cleanup_selection::CategorySelection;
use crate::app::cleanup_state::CleanupAge;
use crate::app::navigation_state::ThemeMode;
use crate::domain::cleanup::{test_candidate, CleanupCategoryId as Category, CleanupDeleteMode};
use crate::domain::icon_area::IconAreas;
use crate::domain::icon_pack::{IconPack, IconStyle};
use crate::infrastructure::windows::formatting::format_size;
use eframe::egui::{pos2, vec2, Event, Pos2, Rect, Vec2};

mod filters;
mod input;
mod review_table;

fn review(count: usize) -> CleanupState {
    let mut state = CleanupState::new();
    state.begin_scan(0);
    state.review_categories = vec![
        Category::UserTemp,
        Category::SystemTemp,
        Category::CrashDumps,
    ];
    state.accept_scan_result(
        (0..count)
            .map(|index| {
                let category = if index < 2 {
                    Category::UserTemp
                } else {
                    Category::CrashDumps
                };
                let mut item = test_candidate(format!("file{index:05}.tmp"), category, 1024);
                item.modified_unix = 1_700_000_000;
                item
            })
            .collect(),
        false,
    );
    state
}

struct View {
    ctx: egui::Context,
    icons: SvgIconManager,
    size: Vec2,
    dpi: f32,
    output: egui::FullOutput,
}

impl View {
    fn new(state: &CleanupState, size: Vec2, dpi: f32) -> Self {
        let mut view = Self {
            ctx: settings_ui::context_with_icon_font(),
            icons: SvgIconManager::new(),
            size,
            dpi,
            output: Default::default(),
        };
        theme::apply_theme_visuals(&view.ctx, ThemeMode::Dark);
        view.frame(state, vec![]);
        view.frame(state, vec![]);
        view
    }

    fn frame(&mut self, state: &CleanupState, events: Vec<Event>) -> ReviewActions {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(self.dpi);
        let mut actions = ReviewActions::default();
        presentation::filter_held_keys(&self.ctx, &mut input);
        self.output = self.ctx.run_ui(input, |ui| {
            actions = dialog(ui.ctx(), state, "C:", &mut self.icons);
        });
        actions
    }

    fn texts(&self) -> impl Iterator<Item = (&str, Rect)> {
        self.output.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(text) => Some((
                text.galley.job.text.as_str(),
                text.galley.rect.translate(text.pos.to_vec2()),
            )),
            _ => None,
        })
    }

    fn find(&self, text: &str) -> Rect {
        self.texts()
            .find(|(s, _)| *s == text)
            .unwrap_or_else(|| panic!("Missing {text}"))
            .1
    }

    fn enlarge_text(&mut self, state: &CleanupState) {
        let mut fonts = egui::FontDefinitions::default();
        fonts.families.insert(
            egui::FontFamily::Name("icons".into()),
            fonts.families[&egui::FontFamily::Proportional].clone(),
        );
        crate::ui::fonts::sizing::apply(&mut fonts, crate::ui::fonts::sizing::MAX);
        self.ctx.set_fonts(fonts);
        self.frame(state, vec![]);
        self.frame(state, vec![]);
    }

    fn pointer(&mut self, state: &CleanupState, pos: Pos2, pressed: bool) -> ReviewActions {
        self.frame(
            state,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        )
    }

    fn click(&mut self, state: &CleanupState, pos: Pos2) -> ReviewActions {
        self.pointer(state, pos, true);
        self.pointer(state, pos, false)
    }
}

#[test]
fn navigation_does_not_select_and_the_table_uses_the_active_range() {
    let mut state = review(5);
    let mut view = View::new(&state, vec2(1100.0, 800.0), 1.0);
    let crash = view.find(&t!("cleanup.category.crash_dumps"));
    view.click(&state, crash.center()).list.apply(&mut state);
    assert_eq!(state.active_category, Some(Category::CrashDumps));
    assert_eq!(state.selection.selected_count(), 5);
    view.frame(&state, vec![]);
    let item = view.find("file00002.tmp");
    view.click(&state, item.center()).list.apply(&mut state);
    assert!(!state.selection.is_selected(2));
    assert_eq!(
        state.selection.groups()[1].selection(),
        CategorySelection::Partial
    );
    assert_eq!(state.selection.selected_bytes(), 4096);
    view.frame(&state, vec![]);
    view.find(&format_size(4096));
    let header_check = view.find(&t!("list_view.name")).left_center() - vec2(16.0, 0.0);
    view.click(&state, header_check).list.apply(&mut state);
    assert_eq!(state.selection.selected_count(), 5);
    view.click(&state, header_check).list.apply(&mut state);
    assert_eq!(state.selection.selected_count(), 2);
    assert!(state.selection.is_selected(0));
    let user = view.find(&t!("cleanup.category.user_temp"));
    view.click(&state, user.left_center() - vec2(40.0, 0.0))
        .list
        .apply(&mut state);
    assert_eq!(state.active_category, Some(Category::CrashDumps));
    assert_eq!(state.selection.selected_count(), 0);
    view.frame(&state, vec![]);
    let confirm = view.find(&t!("delete_engine.confirm_permanent")).center();
    assert!(!view.click(&state, confirm).confirm);
}

#[test]
fn empty_categories_leave_age_filter_and_other_selections_available() {
    let mut state = review(2);
    let mut view = View::new(&state, vec2(800.0, 520.0), 1.5);
    let system = view.find(&t!("cleanup.category.system_temp"));
    view.click(&state, system.center()).list.apply(&mut state);
    view.frame(&state, vec![]);
    view.find(&t!("cleanup.empty_category"));
    assert_eq!(state.selection.selected_count(), 2);
    let toggle = view.find(&t!("cleanup.recycle_toggle"));
    let action = view.click(&state, toggle.center());
    assert_eq!(action.mode, Some(CleanupDeleteMode::RecycleBin));
    assert!(!action.confirm);
    state.delete_mode = action.mode.unwrap();
    view.frame(&state, vec![]);
    view.find(&t!("cleanup.recycle_bin_note"));
    let clean = view.find(&t!("cleanup.clean_button"));
    assert!(view.click(&state, clean.center()).confirm);
    let empty = review(0);
    view.frame(&empty, vec![]);
    view.find(&t!("cleanup.no_candidates"));
    let age = view.find(&t!("cleanup.age_24h"));
    assert_eq!(
        view.click(&empty, age.center()).rescan_age,
        Some(CleanupAge::Day)
    );
}

#[test]
fn smallest_zoomed_window_keeps_files_visible_and_clicks_on_target() {
    let mut state = review(45);
    state.scan_truncated = true;
    let mut view = View::new(&state, vec2(400.0, 260.0), 2.0);
    let name = view.find("file00000.tmp");
    assert!(name.bottom() < view.find(&t!("cleanup.recycle_toggle")).top());
    let action = view.click(&state, name.center());
    assert!(!action.confirm);
    action.list.apply(&mut state);
    assert_eq!(state.selection.selected_count(), 44);
    let age = view.find(&t!("cleanup.age_24h"));
    assert_eq!(
        view.click(&state, age.center()).rescan_age,
        Some(CleanupAge::Day)
    );

    view.enlarge_text(&state);
    let first = view.find("file00000.tmp");
    let toggle = view.find(&t!("cleanup.recycle_toggle"));
    assert!(first.bottom() < toggle.top());
    view.click(&state, first.center()).list.apply(&mut state);
    assert_eq!(state.selection.selected_count(), 45);
}

#[test]
fn scan_and_details_keep_their_close_action_in_a_small_window() {
    let mut state = CleanupState::new();
    state.begin_scan(0);
    let mut view = View::new(&state, vec2(400., 260.), 2.);
    let cancel = view.find(&t!("cleanup.cancel"));
    assert!(view.click(&state, cancel.center()).close);

    state.phase = CleanupPhase::Completed;
    state.summary = Some(crate::domain::cleanup::CleanupRunSummary {
        deleted_count: 0,
        deleted_bytes: 0,
        skipped: vec![("file.tmp".into(), "in_use".into()); 100],
        aborted: true,
        permanent: false,
        finished_at_unix: 0,
    });
    view.frame(&state, vec![]);
    view.frame(&state, vec![]);
    let close = view.find(&t!("cleanup.close"));
    assert!(close.bottom() <= view.size.y);
    assert!(view.click(&state, close.center()).close);
}

#[test]
fn long_name_has_a_full_path_tooltip_and_keeps_the_other_columns_aligned() {
    let mut state = review(2);
    let mut candidates = state.selection.candidates().to_vec();
    let name = format!("{}.tmp", "file".repeat(20));
    let path = format!("folder/{name}");
    candidates[1].path = path.clone().into();
    state.accept_scan_result(candidates, false);
    let mut view = View::new(&state, vec2(800.0, 520.0), 1.0);
    view.ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let filename = view.find(&name);
    let size = view.find(&format_size(1024));
    assert!(filename.right() < size.left());
    assert_eq!(filename.left(), view.find("file00000.tmp").left());
    view.frame(&state, vec![Event::PointerMoved(filename.center())]);
    for _ in 0..4 {
        view.frame(&state, vec![]);
    }
    view.find(&path);
}

#[test]
fn long_list_is_virtualized_and_scroll_keeps_the_chrome_fixed() {
    let mut state = review(10_000);
    state.active_category = Some(Category::CrashDumps);
    let mut view = View::new(&state, vec2(960.0, 720.0), 1.25);
    let header = view.find(&t!("list_view.name"));
    let footer = view.find(&t!("cleanup.cancel"));
    let item = view.find("file00002.tmp");
    let painted = view.texts().filter(|(s, _)| s.ends_with(".tmp")).count();
    assert!((4..20).contains(&painted));
    view.frame(
        &state,
        vec![
            Event::PointerMoved(item.center()),
            Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -240.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    view.frame(&state, vec![]);
    assert!(!view.texts().any(|(s, _)| s == "file00002.tmp"));
    assert_eq!(view.find(&t!("list_view.name")), header);
    assert_eq!(view.find(&t!("cleanup.cancel")), footer);
}

#[test]
fn review_fits_the_viewport_in_each_theme_and_pack() {
    let mut state = review(45);
    state.active_category = Some(Category::CrashDumps);
    state.scan_truncated = true;
    state.review_categories = Category::ALL.to_vec();
    for (size, dpi) in [(vec2(800.0, 520.0), 2.0), (vec2(1280.0, 800.0), 1.0)] {
        let mut view = View::new(&state, size, dpi);
        for mode in [
            ThemeMode::Light,
            ThemeMode::Dark,
            ThemeMode::DarkDeep,
            ThemeMode::GitHubDark,
            ThemeMode::SoftGraphite,
            ThemeMode::WarmIvory,
            ThemeMode::System,
        ] {
            theme::apply_theme_visuals(&view.ctx, mode);
            for pack in IconPack::ALL {
                crate::ui::icon_pack::remember(
                    &view.ctx,
                    IconStyle {
                        pack,
                        ..Default::default()
                    },
                    IconAreas::ALL,
                );
                view.frame(&state, vec![]);
                let screen = Rect::from_min_size(pos2(0.0, 0.0), size);
                let left = view.find(&t!("cleanup.categories"));
                let active = view.find(&t!("cleanup.category.crash_dumps"));
                let file = view.find("file00002.tmp");
                let note = view.find(&t!("cleanup.permanent_note"));
                let confirm = view.find(&t!("delete_engine.confirm_permanent"));
                assert!(left.right() < file.left() && file.bottom() < note.top());
                assert!(active.left() < file.left() && active.bottom() < note.top());
                assert!(note.bottom() < confirm.top() && screen.contains_rect(confirm));
                assert!(view.find(&t!("cleanup.cancel")).right() < confirm.left());
                assert_eq!(view.ctx.pixels_per_point(), dpi);
            }
        }
    }
}
