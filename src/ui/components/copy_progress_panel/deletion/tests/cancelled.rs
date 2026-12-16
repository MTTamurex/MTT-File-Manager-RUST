use super::*;

#[test]
fn cancellation_only_warns_about_removals_after_processing() {
    for scale in [1.0, 2.0] {
        let mut heights = Vec::new();
        for kind in [OutcomeKind::Completed, OutcomeKind::Cancelled] {
            let ctx = context_with_icon_font();
            crate::ui::interface_scale::apply(&ctx, scale);
            let runtime = CopyRuntime::default();
            let job = runtime.start_delete(vec![PathBuf::from("source/file.txt")], false);
            job.finish(Outcome {
                kind,
                message: None,
            });
            let mut height = 0.0;
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(520.0);
                let before = ui.cursor().top();
                card(ui, &job.operation, &[], Default::default(), false);
                height = ui.cursor().top() - before;
            });
            heights.push(height);
            if kind == OutcomeKind::Cancelled {
                let mut labels = Vec::new();
                for shape in output.shapes {
                    texts(&shape.shape, &mut labels);
                }
                assert_eq!(
                    labels
                        .iter()
                        .filter(|label| *label == &t!("delete_engine.header_recycled", count = 0))
                        .count(),
                    1
                );
                assert_eq!(
                    labels
                        .iter()
                        .filter(|label| **label == t!("operation_ui.close"))
                        .count(),
                    1
                );
                let message = t!("delete_engine.cancelled").to_string();
                assert!(!labels.contains(&message));
                job.operation.deletion.as_ref().unwrap().recycled();
                let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    card(ui, &job.operation, &[], Default::default(), false);
                });
                labels.clear();
                for shape in output.shapes {
                    texts(&shape.shape, &mut labels);
                }
                assert!(labels.contains(&message));
                assert!(
                    labels.contains(&t!("delete_engine.header_recycled", count = 1).into_owned())
                );
            }
        }
        assert!(
            (heights[0] - heights[1]).abs() <= 1.0,
            "Both results must use the compact layout at scale {scale}: {heights:?}"
        );
    }
}
