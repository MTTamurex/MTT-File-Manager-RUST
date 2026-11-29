//! Squarified treemap layout and painting for the disk analyzer view.
//!
//! The layout is recomputed per frame over the current drill-down root only;
//! rectangles below pixel thresholds are pruned so the placed list stays
//! small (hundreds of entries) regardless of volume size.

use crate::app::disk_analysis_model::DiskAnalysisModel;
use crate::app::disk_analysis_query::{ActiveWeights, SizeMetric};
use eframe::egui;
use std::sync::Arc;

pub const HEADER_HEIGHT: f32 = 20.0;
const MIN_FRAME_W: f32 = 70.0;
const MIN_FRAME_H: f32 = 48.0;
const MIN_LEAF_SIZE: f32 = 3.0;
const MAX_DEPTH: u32 = 5;
const GAP: f32 = 2.0;

#[derive(Clone, Copy)]
pub struct PlacedRect {
    pub idx: u32,
    pub rect: egui::Rect,
    pub is_dir: bool,
    /// Whether the frame is large enough for a name/size header band.
    pub header: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    model_ptr: usize,
    root_idx: u32,
    area: egui::Rect,
    metric: SizeMetric,
    /// Identity of the filtered-weights snapshot in use (0 = none).
    weights_id: u64,
}

#[derive(Default)]
pub struct LayoutCache {
    key: Option<LayoutKey>,
    placed: Arc<[PlacedRect]>,
}

impl LayoutCache {
    #[allow(clippy::too_many_arguments)]
    pub fn get(
        &mut self,
        model: &Arc<DiskAnalysisModel>,
        root_idx: u32,
        area: egui::Rect,
        metric: SizeMetric,
        weights: Option<&ActiveWeights>,
    ) -> Arc<[PlacedRect]> {
        let key = LayoutKey {
            model_ptr: Arc::as_ptr(model) as usize,
            root_idx,
            area,
            metric,
            weights_id: weights.map(|w| w.id).unwrap_or(0),
        };
        if self.key != Some(key) {
            self.placed = Arc::from(layout(model, root_idx, area, metric, weights));
            self.key = Some(key);
        }
        self.placed.clone()
    }

    pub fn clear(&mut self) {
        self.key = None;
        self.placed = Arc::from([]);
    }
}

/// Layout the children of `root_idx` into `area`. Parents are emitted before
/// their children so hit-testing can pick the deepest entry containing a point.
///
/// Tile weights come from the filtered snapshot when one is attached,
/// otherwise from the plain `metric`.
pub fn layout(
    model: &DiskAnalysisModel,
    root_idx: u32,
    area: egui::Rect,
    metric: SizeMetric,
    weights: Option<&ActiveWeights>,
) -> Vec<PlacedRect> {
    let mut out = Vec::new();
    layout_children(model, root_idx, area, 0, &mut out, metric, weights);
    out
}

fn weight(
    model: &DiskAnalysisModel,
    idx: u32,
    metric: SizeMetric,
    weights: Option<&ActiveWeights>,
) -> f32 {
    match weights {
        Some(w) => w.weights.get(idx as usize).copied().unwrap_or(0) as f32,
        None => {
            let node = &model.nodes[idx as usize];
            metric.subtree(node) as f32
        }
    }
}

fn layout_children(
    model: &DiskAnalysisModel,
    parent: u32,
    rect: egui::Rect,
    depth: u32,
    out: &mut Vec<PlacedRect>,
    metric: SizeMetric,
    weights: Option<&ActiveWeights>,
) {
    if rect.width() < MIN_LEAF_SIZE * 2.0 || rect.height() < MIN_LEAF_SIZE * 2.0 {
        return;
    }
    let child_slice = model.children(parent);
    let total_weight: f32 = child_slice
        .iter()
        .map(|&child| weight(model, child, metric, weights))
        .sum();
    if total_weight <= 0.0 {
        return;
    }
    let children: Vec<(u32, f32)> = child_slice
        .iter()
        .map(|&child| (child, weight(model, child, metric, weights)))
        .filter(|(_, w)| *w > 0.0)
        .collect();
    if children.is_empty() {
        return;
    }

    for (idx, r) in squarify(&children, rect, total_weight) {
        let node = &model.nodes[idx as usize];
        if node.is_dir {
            let header = r.width() >= MIN_FRAME_W && r.height() >= MIN_FRAME_H;
            out.push(PlacedRect {
                idx,
                rect: r,
                is_dir: true,
                header,
            });
            if header && depth < MAX_DEPTH && !node.is_reparse {
                let content = egui::Rect::from_min_max(
                    egui::pos2(r.min.x + GAP, r.min.y + HEADER_HEIGHT),
                    egui::pos2(r.max.x - GAP, r.max.y - GAP),
                );
                layout_children(model, idx, content, depth + 1, out, metric, weights);
            }
        } else if r.width() >= MIN_LEAF_SIZE && r.height() >= MIN_LEAF_SIZE {
            out.push(PlacedRect {
                idx,
                rect: r,
                is_dir: false,
                header: false,
            });
        }
    }

    // A very wide directory can have no child large enough for a 3px tile.
    // Keep the current root visible as one aggregate tile instead of showing
    // an empty analyzer for a non-empty directory.
    if depth == 0 && out.is_empty() {
        out.push(PlacedRect {
            idx: parent,
            rect,
            is_dir: true,
            header: rect.width() >= MIN_FRAME_W && rect.height() >= MIN_FRAME_H,
        });
    }
}

/// Weight of one tile under the active basis; used for headers/tooltips so
/// displayed numbers always match the rendered areas.
pub fn tile_value(
    model: &DiskAnalysisModel,
    idx: u32,
    metric: SizeMetric,
    weights: Option<&ActiveWeights>,
) -> u64 {
    match weights {
        Some(w) => w.weights.get(idx as usize).copied().unwrap_or(0),
        None => metric.subtree(&model.nodes[idx as usize]),
    }
}

/// Classic squarified treemap: rows of items are laid along the shortest side
/// of the remaining rectangle while the worst aspect ratio keeps improving.
fn squarify(items: &[(u32, f32)], rect: egui::Rect, total_weight: f32) -> Vec<(u32, egui::Rect)> {
    let mut result = Vec::with_capacity(items.len());
    if total_weight <= 0.0 || rect.width() <= 1.0 || rect.height() <= 1.0 {
        return result;
    }
    let area = rect.width() * rect.height();
    let mut scaled: Vec<(u32, f32)> = items
        .iter()
        .map(|(idx, w)| (*idx, (w * area / total_weight).max(0.001)))
        .collect();
    scaled.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

    let mut remaining = rect;
    let mut i = 0usize;
    while i < scaled.len() && remaining.width() > 0.5 && remaining.height() > 0.5 {
        let side = remaining.width().min(remaining.height()).max(1e-6);
        let mut row: Vec<(u32, f32)> = Vec::new();
        let mut row_sum = 0.0f32;
        let mut row_max = 0.0f32;
        let mut row_min = f32::INFINITY;
        let mut worst = f32::INFINITY;

        while i < scaled.len() {
            let a = scaled[i].1;
            let new_sum = row_sum + a;
            let new_max = a.max(row_max);
            let new_min = a.min(row_min);
            let ratio = worst_ratio(new_sum, new_max, new_min, side);
            if ratio <= worst {
                row.push(scaled[i]);
                row_sum = new_sum;
                row_max = new_max;
                row_min = new_min;
                worst = ratio;
                i += 1;
            } else {
                break;
            }
        }
        if row_sum <= 0.0 {
            i += 1;
            continue;
        }

        if remaining.width() < remaining.height() {
            let band = (row_sum / remaining.width()).min(remaining.height());
            let mut x = remaining.min.x;
            for (idx, a) in &row {
                let w = if band > 0.0 { a / band } else { 0.0 };
                let r = egui::Rect::from_min_max(
                    egui::pos2(x, remaining.min.y),
                    egui::pos2(x + w, remaining.min.y + band),
                );
                result.push((*idx, r.intersect(rect)));
                x += w;
            }
            remaining.min.y += band;
        } else {
            let band = (row_sum / remaining.height()).min(remaining.width());
            let mut y = remaining.min.y;
            for (idx, a) in &row {
                let h = if band > 0.0 { a / band } else { 0.0 };
                let r = egui::Rect::from_min_max(
                    egui::pos2(remaining.min.x, y),
                    egui::pos2(remaining.min.x + band, y + h),
                );
                result.push((*idx, r.intersect(rect)));
                y += h;
            }
            remaining.min.x += band;
        }
    }
    result
}

fn worst_ratio(sum: f32, rmax: f32, rmin: f32, side: f32) -> f32 {
    if sum <= 0.0 || rmin <= 0.0 || rmin == f32::INFINITY || side <= 0.0 {
        return f32::INFINITY;
    }
    let s2 = sum * sum;
    let w2 = side * side;
    ((w2 * rmax) / s2).max(s2 / (w2 * rmin))
}

/// Deepest placed entry containing `pos` (children are emitted after parents).
pub fn hit_test(placed: &[PlacedRect], pos: egui::Pos2) -> Option<&PlacedRect> {
    placed.iter().rev().find(|p| p.rect.contains(pos))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::disk_analysis_model::DiskAnalysisModel;
    use mtt_search_protocol::{DiskAnalysisRecord, DiskAnalysisSnapshot};

    fn model_with_children(sizes: &[u64]) -> DiskAnalysisModel {
        let mut records = vec![DiskAnalysisRecord {
            frn: 5,
            parent_frn: 5,
            name: String::new(),
            size: 0,
            allocated_size: 0,
            is_dir: true,
            is_reparse: false,
        }];
        for (i, size) in sizes.iter().enumerate() {
            records.push(DiskAnalysisRecord {
                frn: 100 + i as u64,
                parent_frn: 5,
                name: format!("f{i}.bin"),
                size: *size,
                allocated_size: *size,
                is_dir: false,
                is_reparse: false,
            });
        }
        DiskAnalysisModel::build(DiskAnalysisSnapshot {
            restricted: Default::default(),
            drive_letter: 'C',
            records,
        })
    }

    #[test]
    fn layout_covers_area_without_overlap() {
        let model = model_with_children(&[100, 300, 600, 50, 250]);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let placed = layout(&model, model.root, area, SizeMetric::Allocated, None);
        // root + 5 leaves
        assert_eq!(placed.len(), 5);

        let total: f32 = placed
            .iter()
            .map(|p| p.rect.width() * p.rect.height())
            .sum();
        let area_total = area.width() * area.height();
        assert!((total - area_total).abs() / area_total < 0.02);

        // Pairwise overlap check (allow 1px tolerance for float drift).
        for a in 0..placed.len() {
            for b in (a + 1)..placed.len() {
                let ra = placed[a].rect.shrink(1.0);
                let rb = placed[b].rect;
                assert!(ra.intersect(rb).width() <= 0.0 || ra.intersect(rb).height() <= 0.0);
            }
        }
    }

    #[test]
    fn areas_proportional_to_weights() {
        let model = model_with_children(&[100, 300]);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let placed = layout(&model, model.root, area, SizeMetric::Allocated, None);
        assert_eq!(placed.len(), 2);
        let a0 = placed[0].rect.width() * placed[0].rect.height();
        let a1 = placed[1].rect.width() * placed[1].rect.height();
        let (big, small) = if a0 > a1 { (a0, a1) } else { (a1, a0) };
        let ratio = big / small;
        assert!((ratio - 3.0).abs() < 0.05, "ratio was {ratio}");
    }

    #[test]
    fn zero_allocation_entries_do_not_distort_layout() {
        let model = model_with_children(&[0, 0, 100]);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let placed = layout(&model, model.root, area, SizeMetric::Allocated, None);
        assert_eq!(placed.len(), 1);
        assert_eq!(model.nodes[placed[0].idx as usize].allocated_size, 100);
    }

    #[test]
    fn cache_reuses_identical_layout() {
        let model = Arc::new(model_with_children(&[100, 300]));
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let mut cache = LayoutCache::default();
        let first = cache.get(&model, model.root, area, SizeMetric::Allocated, None);
        let second = cache.get(&model, model.root, area, SizeMetric::Allocated, None);
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn very_wide_directory_falls_back_to_aggregate_root_tile() {
        let model = model_with_children(&vec![1; 20_000]);
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let placed = layout(&model, model.root, area, SizeMetric::Allocated, None);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].idx, model.root);
        assert_eq!(placed[0].rect, area);
    }

    fn weighted_model() -> DiskAnalysisModel {
        // root(5): big.bin (allocated 900), small sparse file (logical
        // 1<<40, allocated 40 — still visible as a sliver).
        use mtt_search_protocol::DiskAnalysisRecord;
        let sparse = DiskAnalysisRecord {
            frn: 11,
            parent_frn: 5,
            name: "sparse.bin".to_string(),
            size: 1 << 40,
            allocated_size: 40,
            is_dir: false,
            is_reparse: false,
        };
        DiskAnalysisModel::build(DiskAnalysisSnapshot {
            restricted: Default::default(),
            drive_letter: 'C',
            records: vec![
                DiskAnalysisRecord {
                    frn: 5,
                    parent_frn: 5,
                    name: String::new(),
                    size: 0,
                    allocated_size: 0,
                    is_dir: true,
                    is_reparse: false,
                },
                DiskAnalysisRecord {
                    frn: 10,
                    parent_frn: 5,
                    name: "big.bin".to_string(),
                    size: 900,
                    allocated_size: 900,
                    is_dir: false,
                    is_reparse: false,
                },
                sparse,
            ],
        })
    }

    #[test]
    fn metric_changes_layout_proportions() {
        let model = weighted_model();
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));

        // Allocated: big.bin dominates; the sparse tile is sliver-thin but
        // still present because its allocation is nonzero.
        let allocated = layout(&model, model.root, area, SizeMetric::Allocated, None);
        assert_eq!(allocated.len(), 2);

        // Logical: the sparse file now dwarfs everything else; the big.bin
        // tile falls below the 3px visibility threshold and is pruned, so
        // exactly one tile covers the area.
        let logical = layout(&model, model.root, area, SizeMetric::Logical, None);
        assert_eq!(logical.len(), 1);
        assert_eq!(model.nodes[logical[0].idx as usize].name, "sparse.bin");
        let sparse_area = logical[0].rect.width() * logical[0].rect.height();
        assert!(sparse_area > area.width() * area.height() * 0.9);

        // File count metric gives every file equal weight.
        let files = layout(&model, model.root, area, SizeMetric::FileCount, None);
        assert_eq!(files.len(), 2);
        let a0 = files[0].rect.width() * files[0].rect.height();
        let a1 = files[1].rect.width() * files[1].rect.height();
        assert!((a0 - a1).abs() < (area.width() * area.height()) * 0.05);
    }

    #[test]
    fn filtered_weights_drive_layout_and_cache_key() {
        let model = Arc::new(weighted_model());
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));

        // Filter keeps only sparse.bin: big.bin disappears from the layout.
        let mut weights = vec![0u64; model.nodes.len()];
        weights[model
            .nodes
            .iter()
            .position(|n| n.name == "sparse.bin")
            .unwrap()] = 1 << 20;
        let active = ActiveWeights {
            id: 7,
            root: model.root,
            metric: SizeMetric::Logical,
            weights: Arc::new(weights),
            matches: Arc::new(vec![true; model.nodes.len()]),
        };
        let placed = layout(&model, model.root, area, SizeMetric::Logical, Some(&active));
        assert_eq!(placed.len(), 1);
        assert_eq!(model.nodes[placed[0].idx as usize].name, "sparse.bin");

        // Cache treats a different weights id as a different key even when
        // every other input is identical.
        let mut cache = LayoutCache::default();
        let first = cache.get(
            &model,
            model.root,
            area,
            SizeMetric::Allocated,
            Some(&active),
        );
        let other = ActiveWeights {
            id: 8,
            root: model.root,
            metric: SizeMetric::Logical,
            weights: active.weights.clone(),
            matches: active.matches.clone(),
        };
        let second = cache.get(
            &model,
            model.root,
            area,
            SizeMetric::Allocated,
            Some(&other),
        );
        assert!(!Arc::ptr_eq(&first, &second));
        // Same id → reuse.
        let third = cache.get(
            &model,
            model.root,
            area,
            SizeMetric::Allocated,
            Some(&other),
        );
        assert!(Arc::ptr_eq(&second, &third));
    }

    #[test]
    fn zero_weight_subtree_reports_no_tiles() {
        // A folder whose only child has zero allocated bytes yields no tiles
        // under Allocated — callers must show an explicit empty state.
        use mtt_search_protocol::DiskAnalysisRecord;
        let model = DiskAnalysisModel::build(DiskAnalysisSnapshot {
            restricted: Default::default(),
            drive_letter: 'C',
            records: vec![
                DiskAnalysisRecord {
                    frn: 5,
                    parent_frn: 5,
                    name: String::new(),
                    size: 0,
                    allocated_size: 0,
                    is_dir: true,
                    is_reparse: false,
                },
                DiskAnalysisRecord {
                    frn: 6,
                    parent_frn: 5,
                    name: "empty".to_string(),
                    size: 0,
                    allocated_size: 0,
                    is_dir: true,
                    is_reparse: false,
                },
                DiskAnalysisRecord {
                    frn: 7,
                    parent_frn: 6,
                    name: "zero.bin".to_string(),
                    size: 0,
                    allocated_size: 0,
                    is_dir: false,
                    is_reparse: false,
                },
            ],
        });
        let empty_idx = model.nodes.iter().position(|n| n.name == "empty").unwrap() as u32;
        let area = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 400.0));
        let placed = layout(&model, empty_idx, area, SizeMetric::Allocated, None);
        // Zero total weight produces no tiles at all; the UI layer shows an
        // explicit empty state by checking tile_value == 0.
        assert!(placed.is_empty());
        assert_eq!(
            crate::ui::disk_analysis::treemap::tile_value(
                &model,
                empty_idx,
                SizeMetric::Allocated,
                None
            ),
            0
        );
    }
}
