use super::*;
use crate::infrastructure::copy_engine::{OperationText, Outcome, OutcomeKind};
use mtt_copy_engine::ItemFailure;

#[test]
fn failed_items_show_their_own_reasons_and_paths_and_scroll_to_the_last_failure() {
    for (moving, scale) in [(false, 1.), (true, 2.)] {
        let ctx = context_with_icon_font();
        crate::ui::interface_scale::apply(&ctx, scale);
        theme::apply_scroll_style(&ctx);
        ctx.global_style_mut(|style| {
            style.interaction.tooltip_delay = 0.;
            style.interaction.show_tooltips_only_when_still = false;
            if scale == 2. {
                for font in style.text_styles.values_mut() {
                    font.size *= 1.5;
                }
            }
        });
        let runtime = CopyRuntime::default();
        let sources = vec!["source".into()];
        let job = if moving {
            runtime.start_move(sources, "target".into())
        } else {
            runtime.start(sources, "target".into())
        };
        let items = (0..1000)
            .map(|i| ItemFailure {
                path: format!(r"\\?\C:\source\nested\file-{i}.txt").into(),
                reason: format!("I/O {i}"),
            })
            .collect::<Vec<_>>();
        job.finish(Outcome {
            kind: if moving {
                OutcomeKind::Cancelled
            } else {
                OutcomeKind::Failed
            },
            message: Some(OperationText::TransferFailures(items.into())),
        });
        let size = egui::vec2(920., 900.);
        let mut panel = CopyPanelState::default();
        let mut frame = |events| {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events,
                    ..Default::default()
                },
                |ui| {
                    show(ui.ctx(), &runtime.jobs(), &mut panel);
                },
            );
            let mut texts = Vec::new();
            for shape in output.shapes {
                collect(&shape.shape, shape.clip_rect, &mut texts);
            }
            texts
        };
        for _ in 0..8 {
            frame(vec![]);
        }
        let first = frame(vec![]);
        let visible = |texts: &[Text], label: &str| {
            texts
                .iter()
                .find(|t| t.value == label && t.clip.contains_rect(t.rect))
                .map(|t| t.rect)
        };
        let name = visible(&first, "file-0.txt").unwrap();
        assert!(name.bottom() <= visible(&first, "I/O 0").unwrap().top());
        assert!(visible(&first, "I/O 2").is_some());
        assert!(visible(&first, "file-3.txt").is_none());
        assert!(!first.iter().any(|t| t.value == "file-999.txt"));
        frame(vec![egui::Event::PointerMoved(name.center())]);
        for _ in 0..6 {
            frame(vec![]);
        }
        assert_eq!(
            frame(vec![])
                .iter()
                .filter(|t| t.value == r"C:\source\nested\file-0.txt")
                .count(),
            1
        );
        frame(vec![egui::Event::MouseWheel {
            phase: egui::TouchPhase::Move,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., -1_000_000.),
            modifiers: egui::Modifiers::NONE,
        }]);
        for _ in 0..8 {
            frame(vec![]);
        }
        let last = frame(vec![]);
        assert!(visible(&last, "file-999.txt").is_some());
        assert!(visible(&last, "I/O 999").is_some());
        assert!(visible(&last, &t!("operation_ui.close")).is_some());
    }
}
