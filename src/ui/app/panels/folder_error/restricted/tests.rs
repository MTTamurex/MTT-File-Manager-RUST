use super::*;
use crate::app::navigation_state::ThemeMode;
use crate::domain::icon_area::IconAreas;
use crate::domain::icon_pack::{IconPack, IconStyle};
use crate::ui::{icon_loader::elevation_shield, icon_pack};
use egui::{Context, Event, FullOutput, Pos2, RawInput};

const IDLE: State<'static> = State {
    verified: true,
    path: r"C:\Example\Folder",
    can_go_back: true,
    pending: false,
    status: None,
};

fn context() -> Context {
    let ctx = Context::default();
    ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
    theme::apply_theme_visuals(&ctx, ThemeMode::Dark);
    ctx
}

fn frame(
    ctx: &Context,
    size: Vec2,
    state: State<'_>,
    events: Vec<Event>,
) -> (FullOutput, Option<Action>) {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    let mut action = None;
    let output = ctx.run_ui(input, |ui| action = show(ui, 1, state));
    (output, action)
}

fn label(output: &FullOutput, value: &str) -> Rect {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == value => {
                assert!(!text.galley.elided);
                Some(text.galley.rect.translate(text.pos.to_vec2()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing label: {value}"))
}

#[test]
fn centers_the_warning_and_uses_the_system_shield_across_themes_packs_and_dpi() {
    let ctx = context();
    let size = vec2(850.0, 800.0);
    let shield = elevation_shield(&ctx).expect("Windows elevation shield");
    let check = |scale| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(scale);
        let output = ctx.run_ui(input, |ui| assert_eq!(show(ui, 1, IDLE), None));
        let title = label(&output, &t!("panels.folder_access_denied"));
        let note = label(&output, &t!("panels.folder_access_explanation"));
        assert!(
            (title.center().x - size.x / 2.0).abs() < 1.0,
            "{scale}: {title:?}"
        );
        let top = title.top() - TILE - ROW_GAP;
        assert!((top + note.bottom() - size.y).abs() < 3.0, "{top} {note:?}");
        let card = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.width() == MAX_WIDTH => Some(r.rect),
                _ => None,
            })
            .expect("warning card at maximum width");
        assert!((card.center().x - size.x / 2.0).abs() < 1.0);
        assert!(card.contains_rect(label(&output, &t!("panels.folder_access_risk"))));
        let back = label(&output, &t!("toolbar.back"));
        let grant = label(&output, &t!("panels.folder_access_grant"));
        let native = output
            .shapes
            .iter()
            .find(|s| s.shape.texture_id() == shield.id())
            .expect("native shield on the grant button")
            .shape
            .visual_bounding_rect();
        assert!(native.right() < grant.left());
        assert!(back.right() < native.left());
        assert!((back.center().y - grant.center().y).abs() < 1.0);
        assert!((native.center().y - grant.center().y).abs() < 1.0);
        assert_eq!(native.width(), native.height());
    };
    for pack in IconPack::ALL {
        for &weight in pack.weights() {
            icon_pack::remember(&ctx, IconStyle { pack, weight }, IconAreas::ALL);
            for (mode, scale) in [
                (ThemeMode::Light, 1.0),
                (ThemeMode::Dark, 1.25),
                (ThemeMode::DarkDeep, 1.5),
                (ThemeMode::GitHubDark, 2.0),
                (ThemeMode::SoftGraphite, 1.25),
                (ThemeMode::WarmIvory, 1.5),
            ] {
                theme::apply_theme_visuals(&ctx, mode);
                check(scale);
            }
            for dark in [false, true] {
                theme::apply_system_theme_visuals(&ctx, dark);
                check(1.0);
            }
        }
    }
}

#[test]
fn narrow_pane_wraps_the_complete_path_and_warning_and_stacks_the_actions() {
    let ctx = context();
    let path = format!(r"C:\Example\{}\Folder", "a".repeat(180));
    let size = vec2(224.0, 1900.0);
    let (output, _) = frame(
        &ctx,
        size,
        State {
            path: &path,
            ..IDLE
        },
        vec![],
    );
    let mut previous = label(&output, &path);
    assert!(previous.height() > 40.0);
    assert!(previous.left() >= 0.0 && previous.right() <= size.x);
    for value in [
        t!("panels.folder_access_warning_title"),
        t!("panels.folder_access_warning"),
        t!("panels.folder_access_contents"),
        t!("panels.folder_access_programs"),
        t!("panels.folder_access_risk"),
        t!("toolbar.back"),
        t!("panels.folder_access_grant"),
        t!("panels.folder_access_explanation"),
    ] {
        let rect = label(&output, &value);
        assert!(
            rect.top() > previous.bottom(),
            "{value}: {rect:?} overlaps {previous:?}"
        );
        assert!(
            rect.left() >= 0.0 && rect.right() <= size.x,
            "{value}: {rect:?}"
        );
        previous = rect;
    }
}

fn primary(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    }
}

fn click(ctx: &Context, state: State<'_>, name: &str) -> Option<Action> {
    let size = vec2(800.0, 800.0);
    let (output, action) = frame(ctx, size, state, vec![]);
    assert_eq!(action, None);
    let pos = label(&output, name).center();
    let (_, press) = frame(
        ctx,
        size,
        state,
        vec![Event::PointerMoved(pos), primary(pos, true)],
    );
    assert_eq!(press, None);
    frame(ctx, size, state, vec![primary(pos, false)]).1
}

#[test]
fn back_and_grant_are_independent_and_require_an_enabled_click() {
    let ctx = context();
    let back = t!("toolbar.back");
    let grant = t!("panels.folder_access_grant");
    assert_eq!(click(&ctx, IDLE, &back), Some(Action::Back));
    assert_eq!(click(&ctx, IDLE, &grant), Some(Action::Grant));
    assert_eq!(
        click(
            &ctx,
            State {
                can_go_back: false,
                ..IDLE
            },
            &back
        ),
        None
    );
    let pending = State {
        pending: true,
        ..IDLE
    };
    assert_eq!(click(&ctx, pending, &grant), None);
    assert_eq!(click(&ctx, pending, &back), Some(Action::Back));
    let unverified = State {
        verified: false,
        ..IDLE
    };
    assert_eq!(click(&ctx, unverified, &grant), None);
    assert_eq!(click(&ctx, unverified, &back), Some(Action::Back));
}

#[test]
fn a_grant_press_cannot_follow_a_folder_change() {
    let ctx = context();
    let size = vec2(800.0, 800.0);
    let (output, _) = frame(&ctx, size, IDLE, vec![]);
    let pos = label(&output, &t!("panels.folder_access_grant")).center();
    for pressed in [true, false] {
        let path = if pressed {
            IDLE.path
        } else {
            r"C:\Example\Other"
        };
        let (_, action) = frame(
            &ctx,
            size,
            State { path, ..IDLE },
            vec![Event::PointerMoved(pos), primary(pos, pressed)],
        );
        assert_eq!(action, None);
    }
}

#[test]
fn pending_cancelled_and_failed_requests_show_the_existing_messages() {
    let ctx = context();
    for (pending, status, expected) in [
        (true, None, t!("panels.folder_access_pending")),
        (
            false,
            Some(AccessError::Cancelled),
            t!("panels.folder_access_cancelled"),
        ),
        (
            false,
            Some(AccessError::Failed(5)),
            t!("panels.folder_access_failed", code = 5),
        ),
    ] {
        let (output, action) = frame(
            &ctx,
            vec2(400.0, 900.0),
            State {
                pending,
                status,
                ..IDLE
            },
            vec![],
        );
        assert_eq!(action, None);
        let message = label(&output, &expected);
        assert!(message.top() > label(&output, &t!("panels.folder_access_grant")).bottom());
        assert!(message.bottom() < label(&output, &t!("panels.folder_access_explanation")).top());
    }
}

#[test]
fn short_panes_scroll_independently_even_when_showing_the_same_path() {
    let ctx = context();
    let size = vec2(780.0, 265.0);
    let panes = [
        Rect::from_min_size(pos2(10.0, 10.0), vec2(340.0, 230.0)),
        Rect::from_min_size(pos2(375.0, 10.0), vec2(390.0, 230.0)),
    ];
    let draw = |events, generation| {
        let mut actions = [None; 2];
        let output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..Default::default()
            },
            |ui| {
                for (index, pane) in panes.iter().enumerate() {
                    ui.scope_builder(
                        egui::UiBuilder::new().id_salt(index).max_rect(*pane),
                        |ui| {
                            ui.set_clip_rect(*pane);
                            actions[index] = show(ui, generation, IDLE);
                        },
                    );
                }
            },
        );
        (output, actions)
    };
    draw(vec![], 1);
    draw(
        vec![
            Event::PointerMoved(panes[1].center()),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                phase: egui::TouchPhase::Move,
                delta: vec2(0.0, -1500.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
        1,
    );
    let (scrolled, actions) = draw(vec![], 1);
    assert_eq!(actions, [None, None]);
    let title = label(&scrolled, &t!("panels.folder_access_denied"));
    let button = label(&scrolled, &t!("panels.folder_access_grant"));
    assert!(panes[0].contains_rect(title));
    assert!(panes[1].contains_rect(button));
    for (key, action) in [
        ("toolbar.back", Action::Back),
        ("panels.folder_access_grant", Action::Grant),
    ] {
        let pos = label(&scrolled, &t!(key)).center();
        assert_eq!(
            draw(vec![Event::PointerMoved(pos), primary(pos, true)], 1).1,
            [None, None]
        );
        assert_eq!(draw(vec![primary(pos, false)], 1).1, [None, Some(action)]);
    }
    let (reset, _) = draw(vec![], 2);
    assert!(!reset.shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Text(text) if text.galley.text() == t!("panels.folder_access_grant").as_ref())));
}
