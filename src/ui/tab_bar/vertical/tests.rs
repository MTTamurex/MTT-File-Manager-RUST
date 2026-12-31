use super::*;
use crate::app::navigation_state::ThemeMode;
use crate::app::state::sidebar_tree_state::SidebarTreeState;
use crate::domain::icon_pack::{IconPack, IconStyle};
use crate::domain::special_paths::COMPUTER_VIEW_ID;
use crate::tabs::{TabManager, TabManagerSession, MAX_TABS};
use crate::ui::{icon_loader::IconLoader, svg_icons::SvgIconManager};
use egui::{pos2, Event, Modifiers, PointerButton, Pos2};

mod drag;

struct Fixture {
    ctx: egui::Context,
    manager: TabManager,
    tree: SidebarTreeState,
    icons: IconLoader,
    svg: SvgIconManager,
    horizontal: bool,
    compact: bool,
    overlay: bool,
    scale: f32,
    dragging: bool,
    playing_tab: Option<usize>,
    height: f32,
    output: egui::FullOutput,
    rows: Vec<Rect>,
}

impl Fixture {
    fn new(count: usize) -> Self {
        let mut manager = TabManager::new();
        for _ in 1..count {
            manager.new_background_tab_at(COMPUTER_VIEW_ID).unwrap();
        }
        let ctx = settings_ui::context_with_icon_font();
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        Self {
            ctx,
            manager,
            tree: SidebarTreeState::new(Default::default()),
            icons: IconLoader::new(),
            svg: SvgIconManager::default(),
            horizontal: false,
            compact: false,
            overlay: false,
            scale: 1.0,
            dragging: false,
            playing_tab: None,
            height: 400.0,
            output: Default::default(),
            rows: Vec::new(),
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> TabBarAction {
        let mut action = TabBarAction::None;
        let width = if self.compact { 46.0 } else { 184.0 };
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, self.height))),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(self.scale);
        self.output = self.ctx.run_ui(input, |ui| {
            let mut tabs = MainTabs {
                manager: &self.manager,
                tags: &Default::default(),
                pinned_folders: &[],
                live_path: &self.manager.active().path,
                tree: &self.tree,
                auto_expand_tree: false,
                svg_icons: &mut self.svg,
                computer_icon: None,
                icon_loader: &mut self.icons,
                playing_tab: self.playing_tab,
                muted: false,
                dragging_items: self.dragging,
            };
            if self.horizontal {
                egui::Panel::top("tabs")
                    .exact_size(36.0)
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        action = crate::ui::tab_bar::render_tab_bar(ui, &mut tabs)
                    });
                assert_eq!(ui.available_rect_before_wrap().top(), 36.0);
            } else {
                let overlay = self.overlay.then(|| ui.max_rect().with_max_x(184.0));
                action = crate::ui::app::panels::vertical_tabs::show(
                    ui,
                    &mut tabs,
                    width,
                    self.compact,
                    overlay,
                );
                assert_eq!(ui.available_rect_before_wrap().left(), width);
            }
            // Read this pass's geometry before egui swaps the two widget maps.
            self.rows = self
                .manager
                .tabs
                .iter()
                .map(|tab| {
                    ui.ctx()
                        .read_response(egui::Id::new(("main_tab", tab.id)))
                        .unwrap()
                        .rect
                })
                .collect();
        });
        action
    }

    fn click(&mut self, pos: Pos2, button: PointerButton) -> TabBarAction {
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![pointer(pos, button, true)]);
        self.frame(vec![pointer(pos, button, false)])
    }

    fn row(&self, index: usize) -> Rect {
        self.rows[index]
    }
}

fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn vertical_tabs_use_the_sidebar_surface_in_every_theme() {
    let mut f = Fixture::new(1);
    for mode in [
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
        ThemeMode::System,
    ] {
        theme::apply_theme_visuals(&f.ctx, mode);
        let legacy = if f.ctx.global_style().visuals.dark_mode {
            theme::COLOR_DARK_BG
        } else {
            Color32::WHITE
        };
        let sidebar = theme::palette::surface(&f.ctx, legacy);
        for (compact, overlay) in [(false, false), (true, false), (true, true)] {
            f.compact = compact;
            f.overlay = overlay;
            f.frame(vec![]);
            let below_rows = pos2(f.row(0).center().x, f.height - 10.0);
            let fill = f.output.shapes.iter().rev().find_map(|entry| {
                let shape = match &entry.shape {
                    egui::Shape::Vec(parts) => parts.last()?, // Overlay shadow and frame.
                    shape => shape,
                };
                match shape {
                    egui::Shape::Rect(r) if r.rect.contains(below_rows) => Some(r.fill),
                    _ => None,
                }
            });
            assert_eq!(
                fill,
                Some(sidebar),
                "{mode:?} compact={compact} overlay={overlay}"
            );
        }
    }
}

#[test]
fn expanded_and_compact_target_the_same_tabs_and_preserve_workspace_state() {
    let _guard = crate::ui::tab_bar::CAPTION_TEST.lock();
    let mut f = Fixture::new(3);
    f.manager.tabs[0].pinned = true;
    f.manager.switch_to(1);
    let tab = f.manager.active_mut();
    tab.navigation.navigate_to("D:\\".into());
    tab.selected_item = Some(2);
    tab.scroll_offset_y = 123.0;
    tab.scroll_offset_x = 34.0;
    let items = tab.items.clone();
    let all_items = tab.all_items.clone();
    let session = TabManagerSession::from_tab_manager(&f.manager);
    f.horizontal = true;
    f.frame(vec![]);
    let original = f.row(1);
    f.horizontal = false;
    for (compact, overlay) in [(false, false), (true, false), (true, true), (true, false)] {
        f.compact = compact;
        f.overlay = overlay;
        assert!(matches!(f.frame(vec![]), TabBarAction::None));
        let first = f.row(0);
        let last = f.row(2);
        assert_eq!(
            last.center().x,
            if compact && !overlay { 23.0 } else { 92.0 }
        );
        let result = f.click(last.center(), PointerButton::Primary);
        assert!(
            matches!(result, TabBarAction::SwitchTab(2)),
            "compact={compact} overlay={overlay} {last:?} -> {:?}: {result:?}",
            f.row(2)
        );
        assert!(matches!(
            f.click(last.center(), PointerButton::Middle),
            TabBarAction::CloseTab(2)
        ));
        assert!(matches!(
            f.click(first.center(), PointerButton::Middle),
            TabBarAction::None
        ));
        let new_tab = last.center() + vec2(0.0, ROW + GAP);
        assert!(matches!(
            f.click(new_tab, PointerButton::Primary),
            TabBarAction::NewTab
        ));
        let toggle = pos2(if compact && !overlay { 23.0 } else { 162.0 }, 26.0);
        assert!(matches!(
            f.click(toggle, PointerButton::Primary),
            TabBarAction::ToggleCompact
        ));
    }
    f.horizontal = true;
    f.frame(vec![]);
    assert_eq!(f.row(1), original);
    assert_eq!(TabManagerSession::from_tab_manager(&f.manager), session);
    let tab = f.manager.active();
    assert!(std::sync::Arc::ptr_eq(&items, &tab.items));
    assert!(std::sync::Arc::ptr_eq(&all_items, &tab.all_items));
    assert_eq!(tab.selected_item, Some(2));
    assert_eq!((tab.scroll_offset_x, tab.scroll_offset_y), (34.0, 123.0));
    assert!(tab.navigation.can_go_back());
}

#[test]
fn close_button_is_visible_on_selection_hover_and_keyboard_focus_only() {
    let mut f = Fixture::new(2);
    let close = |index: usize| egui::Id::new(("main_tab", index)).with("close");
    f.frame(vec![]);
    assert!(f.ctx.read_response(close(0)).is_some());
    assert!(f.ctx.read_response(close(1)).is_none());
    let second = f.row(1);
    f.ctx
        .memory_mut(|m| m.request_focus(egui::Id::new(("main_tab", 1_usize))));
    f.frame(vec![]);
    assert!(f.ctx.read_response(close(1)).is_some());
    let hit = second.right_center() - vec2(16.0, 0.0);
    assert!(matches!(
        f.click(hit, PointerButton::Primary),
        TabBarAction::CloseTab(1)
    ));
    f.compact = true;
    f.frame(vec![]);
    f.frame(vec![]);
    assert!(f.ctx.read_response(close(0)).is_none());
    assert!(f.ctx.read_response(close(1)).is_none());
}

#[test]
fn tab_menu_and_finder_work_without_selecting_the_target() {
    for compact in [false, true] {
        let mut f = Fixture::new(2);
        f.compact = compact;
        f.frame(vec![]);
        if !compact {
            assert!(matches!(
                f.click(pos2(132.0, 26.0), PointerButton::Primary),
                TabBarAction::FindTab
            ));
        }
        assert!(matches!(
            f.click(f.row(1).center(), PointerButton::Secondary),
            TabBarAction::None
        ));
        f.frame(vec![]);
        assert!(egui::Popup::is_any_open(&f.ctx));
        assert_eq!(f.manager.active_tab, 0);
    }
}

#[test]
fn keyboard_switching_and_speaker_do_not_target_the_close_button() {
    let mut f = Fixture::new(2);
    let id = egui::Id::new(("main_tab", 1_usize));
    f.playing_tab = Some(1);
    f.frame(vec![]);
    let speaker = f.ctx.read_response(id.with("speaker")).unwrap().rect;
    assert!(matches!(
        f.click(speaker.center(), PointerButton::Primary),
        TabBarAction::ToggleMute(1)
    ));
    f.compact = true;
    f.frame(vec![]);
    f.ctx.memory_mut(|m| m.request_focus(id));
    let key = Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert!(matches!(f.frame(vec![key]), TabBarAction::SwitchTab(1)));
}

#[test]
fn temporary_expansion_keeps_scroll_position_and_keyboard_focus() {
    let mut f = Fixture::new(MAX_TABS);
    f.height = 220.0;
    f.compact = true;
    let index = MAX_TABS - 2;
    f.manager.switch_to(index);
    let id = egui::Id::new(("main_tab", f.manager.active().id));
    f.frame(vec![]);
    f.ctx.memory_mut(|m| m.request_focus(id));
    f.frame(vec![]);
    f.frame(vec![]);
    let visible = f.row(index).y_range();
    assert!(f.row(0).bottom() < 0.0);
    assert!(f.ctx.memory(|m| m.has_focus(id)));
    for overlay in [true, false, true, false] {
        f.overlay = overlay;
        f.frame(vec![]);
        assert_eq!(f.row(index).y_range(), visible);
        assert!(f.ctx.memory(|m| m.has_focus(id)));
    }
}

#[test]
fn active_tab_scrolls_into_view_and_long_labels_stay_clear_of_controls() {
    for (theme_mode, pack, scale) in [
        (ThemeMode::Light, IconPack::Lucide, 1.0),
        (ThemeMode::Dark, IconPack::Tabler, 1.25),
        (ThemeMode::GitHubDark, IconPack::Fluent, 1.5),
        (ThemeMode::WarmIvory, IconPack::Solar, 2.0),
    ] {
        let mut f = Fixture::new(MAX_TABS);
        f.height = 220.0;
        f.scale = scale;
        theme::apply_theme_visuals(&f.ctx, theme_mode);
        crate::ui::icon_pack::remember(
            &f.ctx,
            IconStyle {
                pack,
                ..Default::default()
            },
            Default::default(),
        );
        for tab in &mut f.manager.tabs {
            tab.appearance.name = "Long tab title ".repeat(8);
        }
        f.frame(vec![]);
        let top = f.row(0).top();
        for index in [0, MAX_TABS - 1, 8] {
            f.manager.switch_to(index);
            for _ in 0..4 {
                f.frame(vec![]);
            }
            let row = f.row(index);
            assert!(
                row.top() >= top - 1.0 && row.bottom() <= f.height,
                "{row:?}"
            );
            let title = f
                .output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t)
                        if row.contains(t.pos) && t.galley.text().starts_with("Long") =>
                    {
                        Some(t)
                    }
                    _ => None,
                })
                .expect("active title is painted");
            assert!(title.galley.elided);
            assert!(title.pos.x + title.galley.size().x <= row.right() - 24.0);
        }
    }
}
