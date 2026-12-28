//! A missing deletion timestamp can make pairwise comparisons cyclic: two
//! numeric dates may be ordered oppositely by their display strings. Sort
//! homogeneous runs first, then use the fallback rules only to merge them.
use super::{
    apply_order, numeric_date_order, parse_recycle_date_sort_key, stable_sort, FileEntry,
    FoldersPosition, ParsedDate,
};

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Numeric,
    Calendar,
    Text,
}

struct Key {
    source: Source,
    second_group: bool,
    parsed: Option<ParsedDate>,
}

type Row = (usize, Key);

pub(super) fn sort(
    items: &mut [FileEntry],
    descending: bool,
    position: FoldersPosition,
    is_archive: impl Fn(&FileEntry) -> bool,
    #[cfg(test)] work: &super::work_tests::Work,
) {
    let mut rows: Vec<Row> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let second_group = match position {
                FoldersPosition::Mixed => false,
                FoldersPosition::First => !item.is_dir || is_archive(item),
                FoldersPosition::Last => item.is_dir && !is_archive(item),
            };
            let parsed = item.deletion_date().and_then(parse_recycle_date_sort_key);
            let source = if item.modified > 0 || !item.is_recycle_item() {
                Source::Numeric
            } else if parsed.is_some() {
                Source::Calendar
            } else {
                Source::Text
            };
            let key = Key {
                source,
                second_group,
                parsed,
            };
            (index, key)
        })
        .collect();
    #[cfg(test)]
    work.record_order(&rows);

    let compare = |(i, left): &Row, (j, right): &Row| {
        if left.second_group != right.second_group {
            return left.second_group.cmp(&right.second_group);
        }
        let (a, b) = (&items[*i], &items[*j]);
        let order = match (a.deletion_date(), b.deletion_date()) {
            (Some(a_date), Some(b_date)) if a.modified == 0 || b.modified == 0 => {
                match (&left.parsed, &right.parsed) {
                    (Some(a), Some(b)) => a.cmp(b),
                    _ => a_date.cmp(b_date),
                }
            }
            _ => numeric_date_order(a, b),
        };
        if descending {
            order.reverse()
        } else {
            order
        }
    };

    // One stable sort preserves the parallel threshold for the entire listing.
    // Within each source the comparison uses exactly one ordering rule.
    stable_sort(&mut rows, |a, b| {
        #[cfg(test)]
        work.comparison();
        a.1.source.cmp(&b.1.source).then_with(|| compare(a, b))
    });
    if rows[0].1.source == rows[rows.len() - 1].1.source {
        apply_order(items, &mut rows);
        return;
    }

    let calendar = rows.partition_point(|row| row.1.source == Source::Numeric);
    let text = rows.partition_point(|row| row.1.source != Source::Text);
    let mut runs = [&rows[..calendar], &rows[calendar..text], &rows[text..]];
    let mut order = Vec::with_capacity(rows.len());
    loop {
        // For consistent input this selects the stable minimum, even for ties
        // across runs in descending order. For cycles the fixed run order is
        // deterministic and taking only heads preserves every numeric pair.
        let mut best: Option<(usize, &Row)> = None;
        for (index, run) in runs.iter().enumerate() {
            let Some(head) = run.first() else { continue };
            if best.is_none_or(|(_, prior)| {
                #[cfg(test)]
                work.comparison();
                compare(head, prior)
                    .then_with(|| head.0.cmp(&prior.0))
                    .is_lt()
            }) {
                best = Some((index, head));
            }
        }
        let Some((index, head)) = best else { break };
        order.push((head.0, ()));
        runs[index] = &runs[index][1..];
    }
    #[cfg(test)]
    work.record_order(&order);
    apply_order(items, &mut order);
}
