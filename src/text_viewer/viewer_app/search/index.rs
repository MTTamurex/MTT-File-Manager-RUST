//! Case-insensitive matching and compact UTF-8 ranges shared by both views.
use std::collections::VecDeque;
use std::ops::Range;

const CHECKPOINT_STRIDE: usize = 256;

#[derive(Default)]
pub(super) struct OccurrenceIndex {
    deltas: Vec<u8>,
    checkpoints: Vec<OccurrenceCheckpoint>,
    count: usize,
    previous_offset: u32,
    previous_len: u32,
}

#[derive(Clone, Copy)]
struct OccurrenceCheckpoint {
    match_index: usize,
    encoded_offset: usize,
    previous_offset: u32,
    previous_len: u32,
}

impl OccurrenceIndex {
    fn push(&mut self, range: Range<u32>) {
        debug_assert!(!range.is_empty() && range.start >= self.previous_offset);
        if self.count == self.checkpoints.len() * CHECKPOINT_STRIDE {
            self.checkpoints.push(OccurrenceCheckpoint {
                match_index: self.count,
                encoded_offset: self.deltas.len(),
                previous_offset: self.previous_offset,
                previous_len: self.previous_len,
            });
        }
        // Most hits have the same byte length. Reserve zero for a length
        // change (e.g. "i" and "İ") and store every start delta plus one.
        let len = range.end - range.start;
        if len != self.previous_len {
            self.deltas.push(0);
            encode_varint(len, &mut self.deltas);
            self.previous_len = len;
        }
        encode_varint(range.start - self.previous_offset + 1, &mut self.deltas);
        self.previous_offset = range.start;
        self.count += 1;
    }

    pub(super) fn len(&self) -> usize {
        self.count
    }

    fn decode_from(
        &self,
        checkpoint: OccurrenceCheckpoint,
    ) -> impl Iterator<Item = Range<u32>> + '_ {
        let mut cursor = checkpoint.encoded_offset;
        let mut offset = checkpoint.previous_offset;
        let mut len = checkpoint.previous_len;
        std::iter::from_fn(move || {
            let mut delta = decode_varint(&self.deltas, &mut cursor)?;
            if delta == 0 {
                len = decode_varint(&self.deltas, &mut cursor)?;
                delta = decode_varint(&self.deltas, &mut cursor)?;
            }
            offset = offset.checked_add(delta.checked_sub(1)?)?;
            Some(offset..offset.checked_add(len)?)
        })
    }

    pub(super) fn iter_from(&self, index: usize) -> impl Iterator<Item = Range<u32>> + '_ {
        self.checkpoints
            .get(index / CHECKPOINT_STRIDE)
            .into_iter()
            .flat_map(move |&checkpoint| {
                self.decode_from(checkpoint)
                    .skip(index - checkpoint.match_index)
            })
    }

    fn checkpoint_before(&self, target: u32) -> Option<OccurrenceCheckpoint> {
        let index = self
            .checkpoints
            .partition_point(|point| point.previous_offset < target)
            .saturating_sub(1);
        self.checkpoints.get(index).copied()
    }

    pub(super) fn lower_bound(&self, target: u32) -> usize {
        let Some(checkpoint) = self.checkpoint_before(target) else {
            return 0;
        };
        checkpoint.match_index
            + self
                .decode_from(checkpoint)
                .take_while(|hit| hit.start < target)
                .count()
    }

    /// Decode each delta once, even for a large block with many matches.
    pub(super) fn in_range(&self, range: Range<u32>) -> impl Iterator<Item = Range<u32>> + '_ {
        self.checkpoint_before(range.start)
            .into_iter()
            .flat_map(|checkpoint| self.decode_from(checkpoint))
            .skip_while(move |hit| hit.start < range.start)
            .take_while(move |hit| hit.start < range.end)
    }
}

fn encode_varint(mut value: u32, target: &mut Vec<u8>) {
    while value >= 0x80 {
        target.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    target.push(value as u8);
}

fn decode_varint(bytes: &[u8], cursor: &mut usize) -> Option<u32> {
    let mut value = 0u32;
    let mut shift = 0;
    loop {
        let byte = *bytes.get(*cursor)?;
        *cursor += 1;
        value |= u32::from(byte & 0x7f).checked_shl(shift)?;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
        if shift >= 32 {
            return None;
        }
    }
}

pub(super) fn find_occurrences(
    content: &str,
    line_offsets: &[u32],
    query: &str,
) -> OccurrenceIndex {
    let normalized_query = query
        .chars()
        .flat_map(char::to_lowercase)
        .collect::<Vec<_>>();
    let mut occurrences = OccurrenceIndex::default();
    if normalized_query.is_empty() {
        return occurrences;
    }

    let prefix = prefix_table(&normalized_query);
    let mut source_starts = VecDeque::with_capacity(normalized_query.len().min(4096));
    for (line_index, &line_start) in line_offsets.iter().enumerate() {
        let line = line_at(content, line_offsets, line_index);
        let mut matched = 0usize;
        source_starts.clear();
        for (byte_index, character) in line.char_indices() {
            let absolute_offset = line_start + byte_index as u32;
            for normalized in character.to_lowercase() {
                while matched > 0 && normalized_query[matched] != normalized {
                    matched = prefix[matched - 1];
                }
                if normalized_query[matched] == normalized {
                    matched += 1;
                }
                source_starts.push_back(absolute_offset);
                if source_starts.len() > normalized_query.len() {
                    source_starts.pop_front();
                }
                if matched == normalized_query.len() {
                    let start = *source_starts.front().expect("matched source character");
                    // Keep both original UTF-8 boundaries, even when one
                    // character expands to multiple lowercase characters.
                    occurrences.push(start..absolute_offset + character.len_utf8() as u32);
                    matched = prefix[matched - 1];
                }
            }
        }
    }

    occurrences
}

fn line_at<'a>(content: &'a str, line_offsets: &[u32], line_index: usize) -> &'a str {
    let start = line_offsets[line_index] as usize;
    let mut end = line_offsets
        .get(line_index + 1)
        .map(|offset| *offset as usize)
        .unwrap_or(content.len());
    if content.as_bytes().get(end.saturating_sub(1)) == Some(&b'\n') {
        end -= 1;
    }
    if content.as_bytes().get(end.saturating_sub(1)) == Some(&b'\r') {
        end -= 1;
    }
    &content[start..end]
}

fn prefix_table(query: &[char]) -> Vec<usize> {
    let mut prefix = vec![0; query.len()];
    let mut matched = 0usize;
    for index in 1..query.len() {
        while matched > 0 && query[index] != query[matched] {
            matched = prefix[matched - 1];
        }
        if query[index] == query[matched] {
            matched += 1;
        }
        prefix[index] = matched;
    }
    prefix
}

#[cfg(test)]
mod tests {
    use super::super::super::build_line_offsets;
    use super::*;

    #[test]
    fn stores_overlapping_occurrences_compactly() {
        let offsets = build_line_offsets("banana");
        let occurrences = find_occurrences("banana", &offsets, "ana");

        assert_eq!(occurrences.len(), 2);
        assert_eq!(occurrences.iter_from(0).collect::<Vec<_>>(), [1..4, 3..6]);
        assert!(occurrences.deltas.len() < occurrences.len() * 4);
    }

    #[test]
    fn maps_case_insensitive_unicode_matches_to_original_utf8_ranges() {
        let content = "猫Café\n";
        let offsets = build_line_offsets(content);
        let occurrences = find_occurrences(content, &offsets, "CAFÉ");

        assert_eq!(occurrences.iter_from(0).next(), Some(3..8));
    }

    #[test]
    fn matches_dotted_i_without_returning_an_invalid_utf8_range() {
        let content = "İiİ";
        let offsets = build_line_offsets(content);
        let occurrences = find_occurrences(content, &offsets, "i");
        assert_eq!(
            occurrences.iter_from(0).collect::<Vec<_>>(),
            [0..2, 2..3, 3..5]
        );
        let occurrences = find_occurrences(content, &offsets, "\u{307}");
        assert_eq!(occurrences.iter_from(0).collect::<Vec<_>>(), [0..2, 3..5]);
    }

    #[test]
    fn occurrence_checkpoints_support_random_access() {
        let mut occurrences = OccurrenceIndex::default();
        for offset in 0..1024u32 {
            occurrences.push(offset * 2..offset * 2 + 1);
        }

        assert_eq!(occurrences.len(), 1024);
        assert_eq!(occurrences.iter_from(0).next(), Some(0..1));
        assert_eq!(occurrences.iter_from(255).next(), Some(510..511));
        assert_eq!(occurrences.iter_from(256).next(), Some(512..513));
        assert_eq!(occurrences.iter_from(1023).next(), Some(2046..2047));
        assert_eq!(occurrences.iter_from(1024).next(), None);
        assert_eq!(occurrences.lower_bound(513), 257);
        assert_eq!(
            occurrences.in_range(510..515).collect::<Vec<_>>(),
            [510..511, 512..513, 514..515]
        );
        assert_eq!(occurrences.in_range(1024..2048).count(), 512);
    }

    #[test]
    fn checkpoints_preserve_lengths_across_multibyte_deltas_and_unicode_changes() {
        let mut occurrences = OccurrenceIndex::default();
        let ranges = (0..600u32)
            .map(|i| {
                let start = i * 300;
                let len = if (100..512).contains(&i) { 255 } else { 1 };
                start..start + len
            })
            .collect::<Vec<_>>();
        for hit in &ranges {
            occurrences.push(hit.clone());
        }
        for i in [0, 99, 100, 255, 256, 257, 511, 512, 599] {
            let hit = &ranges[i];
            assert_eq!(occurrences.lower_bound(hit.start), i);
            assert_eq!(occurrences.iter_from(i).next().as_ref(), Some(hit));
            assert_eq!(occurrences.in_range(hit.clone()).next().as_ref(), Some(hit));
        }
    }

    #[test]
    fn dense_overlaps_reuse_the_length_and_decode_sequentially() {
        let text = "a".repeat(40_000);
        let hits = find_occurrences(&text, &[0], &"a".repeat(1_000));
        assert_eq!(hits.len(), 39_001);
        assert!(hits.deltas.len() <= hits.len() + 3);
        assert!(hits
            .in_range(0..40_000)
            .eq((0..39_001).map(|i| i..i + 1_000)));
    }

    #[test]
    fn searches_each_line_independently() {
        let content = "sea\nurch";
        let offsets = build_line_offsets(content);
        let occurrences = find_occurrences(content, &offsets, "search");

        assert_eq!(occurrences.len(), 0);
    }
}
