use super::{
    description_tests::{raw_input, text_bounds},
    *,
};
use crate::app::command_palette::catalog::COMMANDS;
use crate::ui::components::settings_ui::context_with_icon_font;

#[test]
fn palette_fits_the_viewport_and_switches_to_stacked_panes_at_narrow_widths() {
    for (size, horizontal) in [
        (egui::vec2(1200.0, 900.0), true),
        (egui::vec2(700.0, 480.0), true),
        (egui::vec2(450.0, 360.0), false),
        (egui::vec2(400.0, 260.0), false),
    ] {
        for scale in [1.0, 1.5] {
            let ctx = context_with_icon_font();
            ctx.global_style_mut(|style| {
                for font in style.text_styles.values_mut() {
                    font.size *= scale;
                }
            });
            let mut state = CommandPaletteState::default();
            state.open(None);
            let context = CommandContext {
                can_add_tab: true,
                ..Default::default()
            };
            let render = |state: &mut CommandPaletteState| {
                ctx.run_ui(raw_input(size), |ui| {
                    render_dialog(ui.ctx(), state, &context, &ShortcutBindings::default());
                })
            };
            for _ in 0..5 {
                render(&mut state);
            }
            let output = render(&mut state);
            let modal = ctx
                .memory(|memory| memory.area_rect(egui::Id::new("command_palette_modal")))
                .unwrap();
            assert!(
                egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(modal),
                "{size:?}: {modal:?}"
            );
            let (title, _) = text_bounds(&output, &t!("command_palette.title")).unwrap();
            let (first_row, list_clip) =
                text_bounds(&output, &t!(Command::NewTab.label_key())).unwrap();
            assert!(
                list_clip.expand(1.0).contains_rect(first_row),
                "first command must be readable: {size:?}, {scale}, {first_row:?}, {list_clip:?}"
            );
            let (details, details_clip) =
                text_bounds(&output, &t!("command_palette.command_details")).unwrap();
            let (run, _) = text_bounds(&output, &t!("command_palette.run")).unwrap();
            let input = ctx.read_response(input_id()).unwrap();
            assert!(title.bottom() <= input.rect.top());
            assert!(input.rect.bottom() < first_row.top());
            if horizontal {
                assert!(details.left() >= list_clip.right());
                assert!((details_clip.top() - list_clip.top()).abs() < 1.0);
            } else {
                assert!(details.top() >= list_clip.bottom());
            }
            assert!(run.top() >= details_clip.bottom());

            state.details_hidden = true;
            let hidden = render(&mut state);
            assert!(text_bounds(&hidden, &t!("command_palette.command_details")).is_none());
            let (_, expanded_clip) =
                text_bounds(&hidden, &t!(Command::NewTab.label_key())).unwrap();
            assert!(
                expanded_clip.width() > list_clip.width()
                    || expanded_clip.height() > list_clip.height()
            );
        }
    }
}

#[test]
fn narrow_category_strip_scrolls_with_a_regular_mouse_wheel() {
    let ctx = context_with_icon_font();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    let mut state = CommandPaletteState::default();
    state.open(None);
    state.query = t!("command_palette.tabs").to_string();
    let render = |state: &mut CommandPaletteState, events| {
        let mut raw = raw_input(egui::vec2(400.0, 350.0));
        raw.events = events;
        ctx.run_ui(raw, |ui| {
            render_dialog(
                ui.ctx(),
                state,
                &CommandContext::default(),
                &ShortcutBindings::default(),
            );
        })
    };
    for _ in 0..5 {
        render(&mut state, vec![]);
    }
    let output = render(&mut state, vec![]);
    let (all, _) = text_bounds(&output, &t!("command_palette.all")).unwrap();
    let (tools, clip) = text_bounds(&output, &t!("command_palette.tools")).unwrap();
    assert!(
        !clip.contains_rect(tools),
        "the last category must start outside the strip"
    );
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -400.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    };
    render(
        &mut state,
        vec![egui::Event::PointerMoved(all.center()), wheel],
    );
    // egui distributes wheel motion across frames before the strip is repainted.
    for _ in 0..12 {
        render(&mut state, vec![]);
    }
    let output = render(&mut state, vec![]);
    let (tools, clip) = text_bounds(&output, &t!("command_palette.tools")).unwrap();
    assert!(clip.expand(1.0).contains_rect(tools), "{tools:?}, {clip:?}");

    state.close(&ctx);
    state.open(None);
    let output = render(&mut state, vec![]);
    let (all, clip) = text_bounds(&output, &t!("command_palette.all")).unwrap();
    assert!(
        clip.contains_rect(all),
        "All should be visible immediately on reopening"
    );
}

#[test]
fn narrow_rows_never_show_a_wheel_shortcut_without_its_modifiers() {
    use crate::app::shortcuts::{ShortcutAction, ShortcutBinding};
    let ctx = context_with_icon_font();
    let mut bindings = ShortcutBindings::default();
    bindings.set(
        ShortcutAction::NextViewMode,
        ShortcutBinding::scroll(true, true, true, false),
    );
    let entry = crate::app::command_palette::search::entries("", &bindings)
        .into_iter()
        .find(|entry| entry.command == Command::NextView)
        .unwrap();
    let wheel = t!("command_palette.wheel_down");
    for (width, fits) in [(200.0, false), (640.0, true)] {
        let output = ctx.run_ui(raw_input(egui::vec2(800.0, 300.0)), |ui| {
            ui.set_width(width);
            row::render(ui, &entry, &bindings, "", false, None);
        });
        for part in ["Ctrl", "Alt", "Shift", wheel.as_ref()] {
            assert_eq!(
                text_bounds(&output, part).is_some(),
                fits,
                "{part}, width={width}"
            );
        }
    }
}

#[test]
fn shortcut_caps_clear_the_scrollbar_and_share_the_same_row_alignment() {
    for scale in [1.0, 1.5] {
        for bar_width in [10.0, 18.0] {
            let ctx = context_with_icon_font();
            ctx.global_style_mut(|style| {
                style.animation_time = 0.0;
                style.spacing.scroll.floating = true;
                style.spacing.scroll.bar_width = bar_width;
                for font in style.text_styles.values_mut() {
                    font.size *= scale;
                }
            });
            let mut state = CommandPaletteState::default();
            state.open(None);
            let context = CommandContext {
                can_add_tab: true,
                ..Default::default()
            };
            let bindings = ShortcutBindings::default();
            let size = egui::vec2(1200.0, 900.0);
            for _ in 0..6 {
                let _ = ctx.run_ui(raw_input(size), |ui| {
                    render_dialog(ui.ctx(), &mut state, &context, &bindings);
                });
            }
            let output = ctx.run_ui(raw_input(size), |ui| {
                render_dialog(ui.ctx(), &mut state, &context, &bindings);
            });
            let (first, list_clip) =
                text_bounds(&output, &t!(Command::NewTab.label_key())).unwrap();
            for command in [Command::CloseTab, Command::ReopenTab] {
                let (label, _) = text_bounds(&output, &t!(command.label_key())).unwrap();
                assert!((first.left() - label.left()).abs() < 1.0);
            }
            let (key, _) = text_bounds(&output, "T").unwrap();
            let (details_title, _) =
                text_bounds(&output, &t!("command_palette.command_details")).unwrap();
            assert!(list_clip.contains_rect(key));
            assert!(details_title.left() - key.right() >= bar_width + 6.0);
        }
    }
}

#[test]
fn every_command_keeps_the_dialog_stable_and_paints_its_own_description() {
    let ctx = context_with_icon_font();
    let mut state = CommandPaletteState::default();
    state.open(None);
    let size = egui::vec2(1200.0, 900.0);
    let render = |state: &mut CommandPaletteState| {
        ctx.run_ui(raw_input(size), |ui| {
            render_dialog(
                ui.ctx(),
                state,
                &CommandContext::default(),
                &ShortcutBindings::default(),
            );
        })
    };
    for _ in 0..6 {
        render(&mut state);
    }
    let baseline = ctx
        .memory(|memory| memory.area_rect(egui::Id::new("command_palette_modal")))
        .unwrap();
    for (index, &command) in COMMANDS.iter().enumerate() {
        state.selected = index;
        let output = render(&mut state);
        let (help, clip) =
            text_bounds(&output, &t!(command.help_key())).unwrap_or_else(|| panic!("{command:?}"));
        assert!(clip.intersects(help));
        let current = ctx
            .memory(|memory| memory.area_rect(egui::Id::new("command_palette_modal")))
            .unwrap();
        assert_eq!(baseline, current);
    }
}

#[test]
fn palette_uses_shared_surfaces_and_icon_packs_after_live_appearance_changes() {
    use crate::app::navigation_state::ThemeMode;
    use crate::domain::{
        icon_area::IconAreas,
        icon_pack::{IconPack, IconStyle},
    };
    let ctx = context_with_icon_font();
    let mut state = CommandPaletteState::default();
    state.open(None);
    let context = CommandContext {
        can_add_tab: true,
        ..Default::default()
    };
    let bindings = ShortcutBindings::default();
    let render = |state: &mut CommandPaletteState| {
        ctx.run_ui(raw_input(egui::vec2(1000.0, 760.0)), |ui| {
            render_dialog(ui.ctx(), state, &context, &bindings);
        })
    };
    for _ in 0..6 {
        render(&mut state);
    }
    for theme in [
        ThemeMode::Light,
        ThemeMode::Dark,
        ThemeMode::DarkDeep,
        ThemeMode::GitHubDark,
        ThemeMode::SoftGraphite,
        ThemeMode::WarmIvory,
        ThemeMode::System,
    ] {
        theme::apply_theme_visuals(&ctx, theme);
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let surface = theme::settings_colors(&ctx).card;
        let output = render(&mut state);
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Rect(rect) if rect.fill == surface && rect.rect.height() > 100.0)
        }), "{theme:?}");
    }
    for pack in IconPack::ALL {
        crate::ui::icon_pack::remember(
            &ctx,
            IconStyle {
                pack,
                ..Default::default()
            },
            IconAreas::ALL,
        );
        let output = render(&mut state);
        assert_eq!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default())
        }), pack.is_custom(), "{pack:?}");
    }
}
