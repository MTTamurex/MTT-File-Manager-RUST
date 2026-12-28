use super::*;
use crate::app::copy_panel_state::selection::{Item, Snapshot, Sources};
use crate::app::folder_size_state::FolderSizeState;
use crate::infrastructure::copy_engine::CopyJob;
use crate::infrastructure::delete_engine::confirmation::{
    ask, tests::wait_for_request, Kind, Request,
};

struct Text {
    value: String,
    rect: egui::Rect,
    clip: egui::Rect,
}

fn collect(shape: &egui::epaint::Shape, clip: egui::Rect, texts: &mut Vec<Text>) {
    match shape {
        egui::epaint::Shape::Text(text) => texts.push(Text {
            value: text.galley.job.text.clone(),
            rect: text.galley.rect.translate(text.pos.to_vec2()),
            clip,
        }),
        egui::epaint::Shape::Vec(shapes) => {
            for shape in shapes {
                collect(shape, clip, texts);
            }
        }
        _ => {}
    }
}

struct Fixture {
    ctx: egui::Context,
    runtime: CopyRuntime,
    panel: CopyPanelState,
    job: CopyJob,
    request: std::sync::Arc<Request>,
    worker: Option<std::thread::JoinHandle<bool>>,
    folder_sizes: FolderSizeState,
    screen: egui::Vec2,
    frame: u64,
}

impl Fixture {
    fn new(scale: f32, count: usize) -> Self {
        let paths = (0..count)
            .map(|index| PathBuf::from(format!("source/nested/file-{index:04}.txt")))
            .collect();
        Self::with_paths(scale, Kind::Recycle, paths)
    }

    fn with_paths(scale: f32, kind: Kind, paths: Vec<PathBuf>) -> Self {
        let ctx = context_with_icon_font();
        crate::ui::interface_scale::apply(&ctx, scale);
        ctx.global_style_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let runtime = CopyRuntime::default();
        let job = runtime.start_delete(paths, kind == Kind::Permanent);
        let operation = job.operation.clone();
        let worker = std::thread::spawn(move || ask(&operation, kind, &operation.sources));
        let request = wait_for_request(&job.operation);
        Self {
            ctx,
            runtime,
            panel: CopyPanelState::default(),
            job,
            request,
            worker: Some(worker),
            folder_sizes: FolderSizeState::for_test(),
            screen: egui::vec2(1200.0, 1000.0),
            frame: 0,
        }
    }

    fn set_selection(&mut self, items: impl IntoIterator<Item = Item>) {
        let (id, operation) = self.runtime.jobs().pop().unwrap();
        let metadata = operation.sources.iter().cloned().zip(items).collect();
        self.panel.metrics.entry(id).or_default().selection = Some(Snapshot::from_listings(
            &self.ctx,
            Sources::Job(operation),
            vec![],
            metadata,
        ));
    }

    fn draw(&mut self, events: Vec<egui::Event>) -> Vec<Text> {
        self.frame += 1;
        let jobs = self.runtime.jobs();
        let panel = &mut self.panel;
        let listing = Selection::from_listing(&[], &self.folder_sizes);
        let output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.screen)),
                time: Some(self.frame as f64 / 60.0),
                events,
                ..Default::default()
            },
            |ui| {
                super::super::super::window::show_with(
                    ui.ctx(),
                    &jobs,
                    panel,
                    false,
                    |ui, job, metrics, reveal| {
                        super::super::super::card(ui, job, metrics, listing, reveal)
                    },
                );
            },
        );
        let mut texts = Vec::new();
        for shape in output.shapes {
            collect(&shape.shape, shape.clip_rect, &mut texts);
        }
        texts
    }

    fn settle(&mut self) -> Vec<Text> {
        for _ in 0..8 {
            self.draw(vec![]);
        }
        self.draw(vec![])
    }

    fn size(&self) -> egui::Vec2 {
        self.ctx
            .memory(|memory| memory.area_rect(egui::Id::new("mtt_copy_progress_panel")))
            .unwrap()
            .size()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.job.operation.progress.cancel();
        if let Some(worker) = self.worker.take() {
            worker.join().unwrap();
        }
    }
}

#[test]
fn confirmation_has_one_question_and_no_progress_or_redundant_summaries() {
    for scale in [1.0, 2.0] {
        let mut fixture = Fixture::new(scale, 5);
        let texts = fixture.settle();
        let question = t!("delete_engine.recycle_confirm", count = 5);
        assert_eq!(
            texts.iter().filter(|text| text.value == question).count(),
            1
        );
        assert_eq!(
            texts
                .iter()
                .filter(|text| text.value == t!("delete_engine.confirm_recycle"))
                .count(),
            2
        );
        for label in [
            t!("copy_engine.elapsed"),
            t!("delete_engine.header_recycled", count = 0),
            t!("delete_engine.header_permanent", count = 0),
            t!("delete_engine.awaiting_confirmation"),
            t!("operation_ui.items", done = 0, total = 5),
        ] {
            assert!(!texts.iter().any(|text| text.value == label));
        }
        assert!(texts.iter().any(|text| text.value == "source/nested"));
        assert!(!texts
            .iter()
            .any(|text| text.value == t!("delete_engine.apply_to_remaining")));
        let question = texts.iter().find(|text| text.value == question).unwrap();
        let first = texts
            .iter()
            .find(|text| text.value == "file-0000.txt")
            .unwrap();
        let cancel = texts
            .iter()
            .find(|text| text.value == t!("copy_engine.cancel"))
            .unwrap();
        let last = texts
            .iter()
            .find(|text| text.value == "file-0004.txt")
            .unwrap();
        assert!(first.rect.top() - question.rect.bottom() >= 10.0);
        assert!(
            (16.0..=48.0).contains(&(first.rect.left() - question.rect.left())),
            "Allow space for the item icon and padding"
        );
        assert!(cancel.rect.top() - last.rect.bottom() >= 10.0);
        for control in [
            t!("copy_engine.cancel"),
            t!("delete_engine.confirm_recycle"),
        ] {
            let text = texts
                .iter()
                .rev()
                .find(|text| text.value == control)
                .unwrap();
            assert!(
                text.clip.contains_rect(text.rect),
                "Clipped confirmation button at scale {scale}"
            );
        }

        fixture
            .job
            .operation
            .deletion
            .as_ref()
            .unwrap()
            .confirmation
            .respond(fixture.request.id, true);
        assert!(fixture.worker.take().unwrap().join().unwrap());
        let texts = fixture.settle();
        assert!(texts
            .iter()
            .any(|text| text.value == t!("copy_engine.elapsed")));
        assert!(texts
            .iter()
            .any(|text| text.value == t!("delete_engine.header_recycled", count = 0)));
        assert!(!texts
            .iter()
            .any(|text| text.value == t!("delete_engine.confirm_recycle")));
    }
}

#[test]
fn recycle_and_permanent_confirmations_show_completed_folder_sizes_by_path() {
    for kind in [Kind::Recycle, Kind::Permanent] {
        let paths = ["a/folder", "b/folder", "a/pending", "a/file.txt"].map(PathBuf::from);
        let mut fixture = Fixture::with_paths(1., kind, paths.to_vec());
        let folder = Item {
            is_dir: true,
            size: None,
        };
        let file = Item {
            is_dir: false,
            size: Some(2048),
        };
        fixture.set_selection([folder, folder, folder, file]);
        fixture
            .folder_sizes
            .cache_completed_folder_size(paths[0].clone(), 1 << 20);
        fixture
            .folder_sizes
            .cache_completed_folder_size(paths[1].clone(), 0);
        fixture.folder_sizes.loading.insert(paths[2].clone());
        fixture.folder_sizes.batch_cache.put(paths[2].clone(), 42);
        // A cached folder at an old path must never override a file's own size.
        fixture
            .folder_sizes
            .cache_completed_folder_size(paths[3].clone(), 100);
        let texts = fixture.settle();
        for (path, size) in paths.iter().zip(["1.00 MB", "0 bytes", "—", "2.00 KB"]) {
            let name = texts
                .iter()
                .find(|text| text.value == path.to_string_lossy())
                .unwrap();
            assert!(texts.iter().any(|text| text.value == size
                && (text.rect.center().y - name.rect.center().y).abs() < 1.
                && text.clip.contains_rect(text.rect)));
        }
        fixture.folder_sizes.loading.remove(&paths[2]);
        fixture
            .folder_sizes
            .cache_completed_folder_size(paths[2].clone(), 123);
        let texts = fixture.draw(vec![]);
        assert!(texts.iter().any(|text| text.value == "123 bytes"));
        assert!(!texts.iter().any(|text| text.value == "—"));
    }
}

#[test]
fn compact_fallback_keeps_the_folder_size_and_permanent_warning_visible() {
    let path = PathBuf::from("source/folder");
    let mut fixture = Fixture::with_paths(1., Kind::RecycleUnavailable, vec![path.clone()]);
    fixture.screen = egui::vec2(400., 260.);
    fixture.set_selection([Item {
        is_dir: true,
        size: None,
    }]);
    fixture
        .folder_sizes
        .cache_completed_folder_size(path, 1 << 30);
    let texts = fixture.settle();
    let visible = |label: &str| {
        texts
            .iter()
            .any(|text| text.value == label && text.clip.contains_rect(text.rect))
    };
    assert!(visible("folder") && visible("1.00 GB"));
    assert!(visible(&t!("operation_ui.irreversible")) || visible(&t!("operation_ui.bypass")));
    assert!(visible(&t!("delete_engine.confirm_permanent")));
}

#[test]
fn large_selection_keeps_five_rows_and_can_scroll_to_the_last_item() {
    for scale in [1.0, 2.0] {
        let mut small = Fixture::new(scale, 5);
        small.settle();
        let small_size = small.size();
        let mut large = Fixture::new(scale, 1000);
        large.set_selection((0..1000).map(|size| Item {
            is_dir: false,
            size: Some(size),
        }));
        let texts = large.settle();
        let size = large.size();
        assert!(
            (size.y - small_size.y).abs() <= 1.0,
            "Selection resized the window: {small_size:?} -> {size:?}"
        );
        let rows: Vec<_> = texts
            .iter()
            .filter(|text| text.value.starts_with("file-") && text.clip.contains_rect(text.rect))
            .collect();
        assert_eq!(
            rows.len(),
            5,
            "Visible rows at scale {scale}: {:?}",
            texts
                .iter()
                .filter(|text| text.value.starts_with("file-"))
                .map(|text| (&text.value, text.rect, text.clip))
                .collect::<Vec<_>>()
        );
        assert!(!texts.iter().any(|text| text.value == "file-0999.txt"));
        assert!(texts
            .iter()
            .any(|text| text.value == "0 bytes" && text.clip.contains_rect(text.rect)));
        assert!(!texts.iter().any(|text| text.value == "999 bytes"));
        let pointer = rows[2].rect.center();
        large.draw(vec![
            egui::Event::PointerMoved(pointer),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -1_000_000.0),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let texts = large.settle();
        assert!(texts
            .iter()
            .any(|text| text.value == "file-0999.txt" && text.clip.contains_rect(text.rect)));
        assert!(texts
            .iter()
            .any(|text| text.value == "999 bytes" && text.clip.contains_rect(text.rect)));
        assert!((large.size().y - size.y).abs() <= 1.0);
    }
}

#[test]
fn filename_tooltip_exposes_the_full_path_without_filling_the_list_with_paths() {
    let mut fixture = Fixture::new(1.0, 1);
    let texts = fixture.settle();
    let row = texts
        .iter()
        .find(|text| text.value == "file-0000.txt")
        .unwrap();
    fixture.draw(vec![egui::Event::PointerMoved(row.rect.center())]);
    let texts = fixture.settle();
    assert!(texts
        .iter()
        .any(|text| text.value == "source/nested/file-0000.txt"));
}
