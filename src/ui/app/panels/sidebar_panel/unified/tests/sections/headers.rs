use super::*;
use crate::domain::icon_pack::{IconPack, IconStyle};
use crate::ui::{app::panels::vertical_tabs, tab_bar::MainTabs};
use egui::{Rect, Shape};
use rust_i18n::t;

#[test]
fn vertical_tabs_align_with_this_pc_and_only_the_sidebar_has_a_divider() {
    with_sidebar(0, 0, false, |ctx, sidebar| {
        crate::ui::icon_pack::remember(
            ctx,
            IconStyle {
                pack: IconPack::Lucide,
                ..Default::default()
            },
            Default::default(),
        );
        let manager = crate::tabs::TabManager::new();
        for (scale, width) in [(1.0, 140.0), (1.25, 184.0), (1.5, 220.0), (2.0, 184.0)] {
            let mut input = RawInput::default();
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            let output = ctx.run_ui(input, |ui| {
                egui::Panel::left("sidebar")
                    .exact_size(240.0)
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| render_sidebar_this_pc(ui, sidebar));
                let mut tabs = MainTabs {
                    manager: &manager,
                    tags: sidebar.tag_definitions,
                    pinned_folders: &[],
                    live_path: &manager.active().path,
                    tree: sidebar.tree_state,
                    auto_expand_tree: false,
                    svg_icons: &mut Default::default(),
                    computer_icon: None,
                    icon_loader: sidebar.icon_loader,
                    playing_tab: None,
                    muted: false,
                    dragging_items: false,
                };
                vertical_tabs::show(ui, &mut tabs, width, false, None);
            });
            let label = |name: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        Shape::Text(text) if text.galley.text() == name => {
                            Some(Rect::from_min_size(text.pos, text.galley.size()))
                        }
                        _ => None,
                    })
                    .expect("visible header title")
            };
            let pc = label(&t!("nav.computer"));
            let tabs = label(&t!("command_palette.tabs"));
            assert_eq!(pc.y_range(), tabs.y_range());
            let mut icons = Vec::new();
            let mut dividers = Vec::new();
            for shape in &output.shapes {
                match &shape.shape {
                    Shape::Mesh(mesh) => {
                        let rect = mesh.calc_bounds();
                        if rect.left() > 240.0 && rect.y_range().contains(tabs.center().y) {
                            assert_eq!(rect.center().y, pc.center().y);
                            icons.push(rect);
                        }
                    }
                    Shape::LineSegment { points, .. }
                        if points[0].y == points[1].y && points[1].x - points[0].x >= width =>
                    {
                        dividers.push(*points);
                    }
                    _ => {}
                }
            }
            icons.sort_by(|a, b| a.left().total_cmp(&b.left()));
            assert_eq!(icons.len(), 4); // Tabs, search and the two chevrons.
            assert!(icons[0].right() < tabs.left() && tabs.right() < icons[1].left());
            assert_eq!(dividers.len(), 1);
            assert_eq!(dividers[0][1].x, 240.0);
            assert!(dividers[0][0].y > pc.bottom());
        }
    });
}
