//! Exercise the widgets with reports and metadata produced by the real workers.
use super::*;
use egui::{vec2, Event, Pos2, Rect, Vec2};
use mtt_search_protocol::{DiskAnalysisRecord, DiskAnalysisSnapshot};
use std::time::{Duration, Instant};

mod input;
mod tables;

pub(super) struct View {
    pub ctx: egui::Context,
    pub state: DiskAnalysisState,
    pub size: Vec2,
    pub dpi: f32,
    pub output: egui::FullOutput,
    pub dir: tempfile::TempDir,
}

impl View {
    pub fn new() -> Self {
        Self::with_sizes([8192, 8192, 8192, 4096, 4096])
    }

    pub(super) fn with_sizes(sizes: impl IntoIterator<Item = usize>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let names = sizes
            .into_iter()
            .enumerate()
            .map(|(i, size)| {
                let name = if i == 1 {
                    format!("{}-{i}.bin", "example".repeat(12))
                } else {
                    format!("file-{i}.bin")
                };
                std::fs::write(dir.path().join(&name), vec![7; size]).unwrap();
                name
            })
            .collect();
        Self::from_files(dir, names)
    }

    pub fn from_files(dir: tempfile::TempDir, names: Vec<String>) -> Self {
        let root = dir.path().to_str().unwrap();
        let (drive, folder) = root.split_once(":\\").unwrap();
        let record = |frn, parent_frn, name: String, size, is_dir| DiskAnalysisRecord {
            frn,
            parent_frn,
            name,
            size,
            allocated_size: size,
            is_dir,
            is_reparse: false,
        };
        let mut records = vec![
            record(5, 5, String::new(), 0, true),
            record(6, 5, folder.to_string(), 0, true),
        ];
        for (i, name) in names.into_iter().enumerate() {
            let path = dir.path().join(&name);
            records.push(record(
                i as u64 + 10,
                6,
                name,
                path.metadata().unwrap().len(),
                false,
            ));
        }
        let mut state = DiskAnalysisState::new();
        state.model = Some(Arc::new(DiskAnalysisModel::build(DiskAnalysisSnapshot {
            drive_letter: drive.chars().next().unwrap(),
            records,
            restricted: Default::default(),
        })));
        state.duplicates.min_size_text = "1".into();
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::app::init_workers::font_definitions_with_embedded_icons());
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        Self {
            ctx,
            state,
            size: vec2(1120.0, 800.0),
            dpi: 1.0,
            output: Default::default(),
            dir,
        }
    }

    pub fn input(&self, events: Vec<Event>) -> egui::RawInput {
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
        input
    }

    pub fn frame(&mut self, events: Vec<Event>) {
        self.output = self.ctx.run_ui(self.input(events), |ui| {
            egui::CentralPanel::default().show(ui, |ui| render(&mut self.state, ui));
        });
    }

    pub fn rects(&self, label: &str) -> Vec<Rect> {
        self.output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                _ => None,
            })
            .collect()
    }

    #[track_caller]
    pub fn click(&mut self, label: &str, nth: usize) {
        let pos = self.rects(label)[nth].center();
        for pressed in [true, false] {
            self.frame(pointer(pos, pressed));
        }
        self.frame(vec![]);
    }

    #[track_caller]
    pub fn tab_to(&mut self, label: &str, frame: fn(&mut Self, Vec<Event>)) -> egui::Id {
        for _ in 0..24 {
            frame(self, key(egui::Key::Tab));
            // Allow scrolling and the previous pass's hit rectangles to settle.
            for _ in 0..3 {
                frame(self, vec![]);
            }
            let Some(id) = self.ctx.memory(|m| m.focused()) else {
                continue;
            };
            let hit = self.ctx.read_response(id).unwrap();
            if hit.rect.height() <= style::COMPACT_HEIGHT + 1.0
                && self
                    .rects(label)
                    .iter()
                    .any(|r| hit.interact_rect.contains(r.center()))
            {
                return id;
            }
        }
        panic!("Control did not receive keyboard focus");
    }

    pub fn scroll(&mut self, pos: Pos2, delta: f32) {
        self.frame(vec![
            Event::PointerMoved(pos),
            Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, delta),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for _ in 0..16 {
            self.frame(vec![]);
        }
    }

    pub fn scan(&mut self) -> Arc<DuplicateReport> {
        self.frame(vec![]);
        assert_eq!(self.state.duplicates.phase, DuplicatePhase::Idle);
        self.click(&t!("disk_analysis.dup_start"), 0);
        assert!(self.state.duplicates.is_running());
        assert_eq!(self.rects(&t!("disk_analysis.dup_cancel")).len(), 1);
        self.finish();
        self.state.duplicates.report.clone().unwrap()
    }

    pub fn finish(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.state.duplicates.is_running() || self.state.duplicates.review.is_pending() {
            assert!(Instant::now() < deadline);
            self.state.duplicates.poll();
            std::thread::yield_now();
        }
        self.frame(vec![]);
        self.frame(vec![]);
    }
}

pub(super) fn pointer(pos: Pos2, pressed: bool) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos),
        Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

pub(super) fn key(key: egui::Key) -> Vec<Event> {
    [true, false]
        .map(|pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        })
        .into()
}

#[test]
fn summary_and_disclosures_use_the_report_and_compare_is_independent() {
    let mut view = View::new();
    let report = view.scan();
    assert_eq!(report.groups.len(), 2);
    let groups = view.rects(&t!("disk_analysis.dup_groups"))[0];
    let space = view.rects(&t!("disk_analysis.dup_potential"))[0];
    let details = t!("disk_analysis.dup_search_details");
    assert_eq!(groups.top(), space.top());
    assert!(space.right() < view.rects(&details)[0].left());
    assert_eq!(
        view.rects(&t!(
            "disk_analysis.dup_up_to",
            size = format_size(report.total_recoverable)
        ))
        .len(),
        1
    );
    let stats = report.stats;
    let counters = t!(
        "disk_analysis.dup_report_stats",
        processed = stats.processed_files,
        candidates = stats.total_candidates,
        bytes = format_size(stats.hashed_bytes)
    );
    assert!(view.rects(&counters).is_empty());
    view.click(&details, 0);
    assert_eq!(view.rects(&counters).len(), 1);
    view.click(&details, 0);
    let group = &report.groups[0];
    let header = t!("disk_analysis.dup_copies", count = group.members.len());
    let name = t!("disk_analysis.col_name");
    assert!(view.rects(&name).is_empty());
    view.click(&header, 0);
    assert_eq!(view.rects(&name).len(), 1);
    let idx = group.members[0].idx;
    let file = view.state.model.as_ref().unwrap().nodes[idx as usize]
        .name
        .clone();
    view.click(&file, 0);
    assert_eq!(view.state.selected, Some(idx));
    view.click(&t!("disk_analysis.dup_compare"), 1);
    view.finish();
    assert_eq!(view.state.duplicates.review.active_group, Some(1));
    assert_eq!(view.state.selected, Some(idx));
    assert_eq!(view.rects(&name).len(), 2); // table and comparison
    assert!(report.groups[1]
        .members
        .iter()
        .all(|m| view.state.duplicates.review.current(m.idx)));
    // The close icon is the rightmost widget on the refresh button's line.
    let refresh = view.rects(&t!("disk_analysis.dup_review_refresh"))[0];
    let close = view
        .output
        .shapes
        .iter()
        .find_map(|s| {
            let egui::Shape::Text(text) = &s.shape else {
                return None;
            };
            let center = text.pos + text.galley.size() * 0.5;
            (center.x > refresh.right() && refresh.y_range().contains(center.y)).then_some(center)
        })
        .unwrap();
    for pressed in [true, false] {
        view.frame(pointer(close, pressed));
    }
    assert!(view.state.duplicates.review.active_group.is_none());
    view.frame(vec![]);
    view.frame(vec![]);
    view.click(&header, 0);
    assert!(view.rects(&name).is_empty());
}

#[test]
fn parallel_search_can_be_cancelled_from_a_short_panel() {
    let mut view = View::new();
    view.frame(vec![]);
    view.click(&read_mode_label(DuplicateReadMode::Conservative), 0);
    view.click(&read_mode_label(DuplicateReadMode::Parallel), 0);
    assert_eq!(view.state.duplicates.read_mode, DuplicateReadMode::Parallel);
    assert_eq!(view.state.duplicates.phase, DuplicatePhase::Idle);
    view.size = vec2(780.0, 64.0);
    view.frame(vec![]);
    view.frame(vec![]);
    view.click(&t!("disk_analysis.dup_start"), 0);
    view.click(&t!("disk_analysis.dup_cancel"), 0);
    assert_eq!(view.state.duplicates.phase, DuplicatePhase::Cancelled);
    assert!(view.state.duplicates.report.is_none());
}

#[test]
fn partial_report_exposes_coverage_even_with_details_closed() {
    let mut view = View::new();
    std::fs::rename(
        view.dir.path().join("file-0.bin"),
        view.dir.path().join("moved.bin"),
    )
    .unwrap();
    let report = view.scan();
    assert_eq!(view.state.duplicates.phase, DuplicatePhase::Partial);
    assert_eq!(report.stats.inaccessible, 1);
    assert_eq!(
        view.rects(&t!("disk_analysis.dup_unchecked_warning", count = 1))
            .len(),
        1
    );
    assert!(view
        .rects(&t!("disk_analysis.dup_inaccessible", count = 1))
        .is_empty());
    view.click(&t!("disk_analysis.dup_unchecked_warning", count = 1), 0);
    assert_eq!(
        view.rects(&t!("disk_analysis.dup_inaccessible", count = 1))
            .len(),
        1
    );
}

#[test]
fn empty_cancelled_and_failed_states_do_not_restart_the_search() {
    let mut view = View::new();
    view.state.duplicates.min_size_text = u64::MAX.to_string();
    let report = view.scan();
    assert!(report.groups.is_empty());
    assert_eq!(view.rects(&t!("disk_analysis.dup_none")).len(), 1);
    view.state.duplicates.report = None;
    for (phase, message) in [
        (
            DuplicatePhase::Cancelled,
            t!("disk_analysis.dup_phase_cancelled"),
        ),
        (DuplicatePhase::Failed, t!("disk_analysis.dup_phase_failed")),
    ] {
        view.state.duplicates.phase = phase;
        view.frame(vec![]);
        assert_eq!(view.rects(&message).len(), 1);
        assert_eq!(view.state.duplicates.phase, phase);
    }
    view.state.duplicates.min_size_text = "0".into();
    view.frame(vec![]);
    view.click(&t!("disk_analysis.dup_start"), 0);
    assert!(!view.state.duplicates.is_running());
    assert_eq!(
        view.rects(&t!("disk_analysis.dup_invalid_min_size")).len(),
        1
    );
}
