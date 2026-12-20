//! Map egui's visual glyphs back to the character order of the search text.
use std::ops::Range;

use eframe::egui::epaint::text::{Glyph, PlacedRow};
use eframe::egui::{Galley, Rect};
use unicode_normalization::char::is_combining_mark;

struct Cluster {
    base: char,
    chars: usize,
    rect: Rect,
}

/// Report one rectangle for all the characters sharing a painted glyph.
/// Shaping happens before wrapping, so a run may span several visual rows.
pub(super) fn visit(galley: &Galley, mut emit: impl FnMut(Range<usize>, Rect)) {
    let lines = galley.rows.chunk_by(|row, _| !row.ends_with_newline);
    let mut offset = 0;
    for (line, rows) in galley.text().split('\n').zip(lines) {
        let mut bytes = line.char_indices();
        let mut visit_cluster = |cluster: Cluster| {
            let start = offset + bytes.offset();
            bytes.nth(cluster.chars - 1);
            let end = offset + bytes.offset();
            if start < end {
                emit(start..end, cluster.rect);
            }
        };
        let surplus = if line.is_ascii() {
            0
        } else {
            let count = rows.iter().map(|row| row.glyphs.len()).sum::<usize>();
            count.saturating_sub(line.chars().count())
        };
        if surplus == 0 {
            for (cluster, _) in clusters(rows, false) {
                visit_cluster(cluster);
            }
        } else {
            for cluster in logical_order(line, rows, surplus) {
                visit_cluster(cluster);
            }
        }
        offset += line.len() + 1;
    }
}

fn clusters(rows: &[PlacedRow], reversed: bool) -> impl Iterator<Item = (Cluster, &[Glyph])> {
    let mut groups = rows
        .iter()
        .flat_map(|row| {
            row.glyphs
                .chunk_by(|_, next| next.advance_width == 0.0)
                .map(move |group| (group, row.pos.to_vec2()))
        })
        .peekable();
    let mut leading_marks = 0;
    std::iter::from_fn(move || loop {
        let (group, pos) = groups.next()?;
        let first = &group[0];
        // In a reversed run, accents and joiners can precede their base.
        // Both carry its character, even if the joiner has no ink.
        let base_len = 1 + leading_marks;
        leading_marks = 0;
        let last = &group[group.len() - 1];
        // Keep Latin ligatures and multi-glyph emoji with their first glyph.
        let can_lead = reversed && !last.chr.is_ascii_alphanumeric();
        let is_mark = |g: &Glyph| {
            g.advance_width == 0.0 && g.chr == last.chr && (can_lead || !g.uv_rect.is_nothing())
        };
        if is_mark(last)
            && (first.advance_width == 0.0
                || first.chr != last.chr
                || (can_lead && last.chr.is_alphanumeric()))
            && groups
                .peek()
                .is_some_and(|(next, _)| next[0].chr == last.chr)
        {
            leading_marks = group.iter().rev().take_while(|g| is_mark(g)).count();
        }
        let end = group.len() - leading_marks;
        if end == 0 {
            continue;
        }
        let tail = &group[1..end];
        let cluster = Cluster {
            base: first.chr,
            chars: base_len + tail.len(),
            rect: first.logical_rect().translate(pos),
        };
        return Some((cluster, tail));
    })
}

fn logical_order(line: &str, rows: &[PlacedRow], mut surplus: usize) -> Vec<Cluster> {
    // egui 0.35 can append a duplicate, zero-width tail to a reversed
    // run: "abc" is laid out as [c,b,a,b°,c°]. The tail spells the
    // original text, including characters with no separate painted glyph.
    let source: Vec<_> = line.chars().collect();
    let mut result: Vec<Cluster> = Vec::new();
    let mut consumed = 0;
    for (cluster, tail) in clusters(rows, true) {
        consumed += cluster.chars;
        let base = cluster.base;
        result.push(cluster);
        // A Latin ligature such as the "fi" in "ifi" can also mirror the
        // preceding letter. An all-ASCII run cannot be right-to-left.
        if surplus == 0
            || tail.is_empty()
            || (base.is_ascii() && tail.iter().all(|g| g.chr.is_ascii()))
        {
            continue;
        }
        let mut repeated = restore_run(&mut result, tail, &source, consumed, surplus);
        if repeated == 0 {
            repeated = restore_unpainted_base(&mut result, tail, &source, consumed, surplus);
        }
        consumed -= repeated;
        surplus -= repeated;
    }
    result
}

// A fallback font can leave a letter before a joiner with zero advance.
// Preserve its position instead of painting its neighbor. A non-joiner
// can precede that letter in visual order, but cannot itself be the base.
fn restore_unpainted_base(
    clusters: &mut Vec<Cluster>,
    tail: &[Glyph],
    source: &[char],
    consumed: usize,
    surplus: usize,
) -> usize {
    let skip = tail.iter().take_while(|g| g.chr == '\u{200c}').count();
    let Some((first, rest)) = tail[skip..].split_first() else {
        return 0;
    };
    if first.chr.is_ascii() || !first.uv_rect.is_nothing() {
        return 0;
    }
    let last = clusters.last_mut().unwrap();
    let letter =
        first.chr != last.base && first.chr.is_alphanumeric() && !is_combining_mark(first.chr);
    if !letter && rest.is_empty() {
        return 0;
    }
    let chars = 1 + rest.len();
    last.chars -= chars;
    let mut rect = last.rect;
    rect.min.x = rect.max.x;
    clusters.push(Cluster {
        base: first.chr,
        chars,
        rect,
    });
    let repeated = restore_run(clusters, rest, source, consumed, surplus);
    if repeated == 0 && !letter {
        // A mark alone belongs to the original cluster.
        clusters.pop();
        clusters.last_mut().unwrap().chars += chars;
    }
    repeated
}

fn extends_base(c: char) -> bool {
    is_combining_mark(c) || matches!(c, '\u{200c}' | '\u{200d}')
}

// Match the visual bases backwards, allowing marks, joiners and ligature
// continuations in the logical text. Verify the candidate against the line
// before changing any character offsets.
fn restore_run(
    clusters: &mut [Cluster],
    tail: &[Glyph],
    source: &[char],
    consumed: usize,
    surplus: usize,
) -> usize {
    let (base, previous) = clusters.split_last_mut().unwrap();
    let mut start = previous.len();
    let mut repeated = 0;
    for glyph in tail {
        if start > 0 && previous[start - 1].base == glyph.chr {
            start -= 1;
            repeated += previous[start].chars;
        }
    }
    if repeated == 0 || repeated > surplus {
        return 0;
    }
    let end = consumed - repeated;
    // A partial mirror can occur in a repeated word, but a font run
    // cannot end between a letter and its combining marks.
    if tail.last().is_some_and(|g| g.chr.is_alphanumeric())
        && source.get(end).is_some_and(|&c| extends_base(c))
    {
        return 0;
    }
    let Some(original) = source.get(end - tail.len()..end) else {
        return 0;
    };
    if original.iter().all(|&ch| extends_base(ch))
        || !original
            .iter()
            .zip(tail)
            .all(|(&ch, g)| ch == g.chr || (g.chr == base.base && extends_base(ch)))
    {
        return 0;
    }

    base.chars -= tail.len();
    clusters[start..].reverse();
    let mut index = start;
    for glyph in tail {
        if clusters.get(index + 1).is_some_and(|c| c.base == glyph.chr) {
            index += 1;
            clusters[index].chars = 1;
        } else {
            clusters[index].chars += 1;
        }
    }
    repeated
}
