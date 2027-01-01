//! Text placement, measurement and truncation for file rows.
use eframe::egui::{Color32, FontId, Pos2, Ui};
use lru::LruCache;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    cell::RefCell,
    hash::{Hash, Hasher},
    num::NonZeroUsize,
};

static FONT_METRICS_REVISION: AtomicU64 = AtomicU64::new(0);

pub(super) fn font_metrics_revision() -> u64 {
    FONT_METRICS_REVISION.load(Ordering::Relaxed)
}

thread_local! {
    static FONT_WIDTH_CACHE: RefCell<LruCache<u64, f32>> = RefCell::new(LruCache::new(NonZeroUsize::new(5000).unwrap()));
    static TRUNCATION_CACHE: RefCell<LruCache<u64, String>> = RefCell::new(LruCache::new(NonZeroUsize::new(2000).unwrap()));
}

pub(super) fn clear_truncation_cache() {
    TRUNCATION_CACHE.with(|cache| cache.borrow_mut().clear());
}

pub(crate) fn clear_font_metrics_cache() {
    FONT_METRICS_REVISION.fetch_add(1, Ordering::Relaxed);
    FONT_WIDTH_CACHE.with(|cache| cache.borrow_mut().clear());
    clear_truncation_cache();
}

/// Place the visible glyphs one physical pixel below the row center,
/// independent of font padding and display scale.
pub(crate) fn paint_row_text(
    ui: &Ui,
    left_center: Pos2,
    text: String,
    font: FontId,
    color: Color32,
) {
    let galley = ui.painter().layout_no_wrap(text, font, color);
    if galley.mesh_bounds.is_positive() {
        let centered_y = left_center.y - galley.mesh_bounds.center().y;
        let origin = Pos2::new(left_center.x, centered_y + 1.0 / galley.pixels_per_point);
        ui.painter().galley(origin, galley, color);
    }
}

pub(super) fn get_cached_text_width(text: &str, font: &FontId, color: Color32, ui: &Ui) -> f32 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hash);
    font.size.to_bits().hash(&mut hash);
    let key = hash.finish();
    FONT_WIDTH_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(width) = cache.get(&key) {
            return *width;
        }
        let width = ui
            .painter()
            .layout_no_wrap(text.to_owned(), font.clone(), color)
            .rect
            .width();
        cache.put(key, width);
        width
    })
}

pub(crate) fn truncate_text_for_column(
    text: &str,
    max_width: f32,
    font: &FontId,
    ui: &Ui,
) -> String {
    truncate(text, max_width, font, ui, Ellipsis::End)
}

/// Like [`truncate_text_for_column`], but keeps both the start and the end of
/// the text (numbering, extension, the last folders of a path) and elides the
/// middle.
pub(crate) fn truncate_text_middle(text: &str, max_width: f32, font: &FontId, ui: &Ui) -> String {
    truncate(text, max_width, font, ui, Ellipsis::Middle)
}

#[derive(Clone, Copy, Hash)]
enum Ellipsis {
    End,
    Middle,
}

fn truncate(text: &str, max_width: f32, font: &FontId, ui: &Ui, ellipsis: Ellipsis) -> String {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hash);
    max_width.to_bits().hash(&mut hash);
    font.size.to_bits().hash(&mut hash);
    ellipsis.hash(&mut hash);
    let key = hash.finish();
    if let Some(value) = TRUNCATION_CACHE.with(|cache| cache.borrow_mut().get(&key).cloned()) {
        return value;
    }
    let result = if get_cached_text_width(text, font, Color32::WHITE, ui) <= max_width {
        text.to_owned()
    } else {
        let available = max_width - get_cached_text_width("...", font, Color32::WHITE, ui);
        let boundaries: Vec<_> = text
            .char_indices()
            .map(|(index, _)| index)
            .chain(std::iter::once(text.len()))
            .collect();
        let char_count = boundaries.len() - 1;
        let width = |part: &str| get_cached_text_width(part, font, Color32::WHITE, ui);
        match ellipsis {
            Ellipsis::End => {
                let kept = longest_fit(char_count, |kept| {
                    width(&text[..boundaries[kept]]) <= available
                });
                format!("{}...", &text[..boundaries[kept]])
            }
            Ellipsis::Middle => {
                let parts = |kept| {
                    let (head, tail) = middle_split(kept);
                    (
                        &text[..boundaries[head]],
                        &text[boundaries[char_count - tail]..],
                    )
                };
                let kept = longest_fit(char_count, |kept| {
                    let (head, tail) = parts(kept);
                    width(head) + width(tail) <= available
                });
                let (head, tail) = parts(kept);
                format!("{head}...{tail}")
            }
        }
    };
    TRUNCATION_CACHE.with(|cache| cache.borrow_mut().put(key, result.clone()));
    result
}

/// The most characters, up to `max`, that still satisfy `fits` (which holds
/// for 0 and stops holding past some count).
fn longest_fit(max: usize, fits: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, max);
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(middle) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}

/// Characters kept before and after the ellipsis; the start gets the odd one.
fn middle_split(kept: usize) -> (usize, usize) {
    (kept.div_ceil(2), kept / 2)
}

#[cfg(test)]
#[path = "font_metrics_tests.rs"]
mod tests;
