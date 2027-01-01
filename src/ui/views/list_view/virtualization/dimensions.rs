//! Request only the columns and rows that survived clipping. In grouped views
//! the next row on screen can be far away in the original file array.
use super::{ColumnWidths, ListViewContext};
use crate::application::grouping::{GroupKey, GroupProjection, GroupSection};
use crate::domain::list_columns::ColumnId;
use crate::ui::cache::FxHashSet;
use eframe::egui;

const LOOKAHEAD: usize = 8;

pub(super) struct GroupEdges {
    pub first: (usize, usize),
    pub last: (usize, usize),
}

fn neighbors(
    visible: &[usize],
    count: usize,
    groups: &GroupProjection,
    collapsed: &FxHashSet<GroupKey>,
    edges: Option<GroupEdges>,
    scrolling_up: Option<bool>,
) -> Vec<usize> {
    let mut nearby = Vec::new();
    let (Some(&first), Some(&last)) = (visible.first(), visible.last()) else {
        return nearby;
    };
    let above = scrolling_up != Some(false);
    let below = scrolling_up != Some(true);
    if let Some(edges) = edges {
        let sections = &groups.sections;
        let expanded = |section: &&GroupSection| !collapsed.contains(&section.key);
        if below {
            let (section, row) = edges.last;
            nearby.extend(
                sections[section].item_indices[row + 1..]
                    .iter()
                    .chain(
                        sections[section + 1..]
                            .iter()
                            .filter(expanded)
                            .flat_map(|s| s.item_indices.iter()),
                    )
                    .take(LOOKAHEAD),
            );
        }
        if above {
            let (section, row) = edges.first;
            nearby.extend(
                sections[section].item_indices[..row]
                    .iter()
                    .rev()
                    .chain(
                        sections[..section]
                            .iter()
                            .rev()
                            .filter(expanded)
                            .flat_map(|s| s.item_indices.iter().rev()),
                    )
                    .take(LOOKAHEAD),
            );
        }
    } else {
        if below {
            nearby.extend((last + 1..count).take(LOOKAHEAD));
        }
        if above {
            nearby.extend((0..first).rev().take(LOOKAHEAD));
        }
    }
    nearby
}

pub(super) fn request(
    ui: &egui::Context,
    ctx: &mut ListViewContext,
    widths: &ColumnWidths,
    edges: Option<GroupEdges>,
    scrolling_up: Option<bool>,
) {
    if !widths
        .cells
        .iter()
        .any(|cell| matches!(cell.id, ColumnId::Media(_)))
    {
        ctx.columns.request_dimensions(ui, std::iter::empty());
        return;
    }
    let visible = &ctx.autofit_visible_indices;
    let items = ctx.items;
    let nearby = neighbors(
        visible,
        items.len(),
        ctx.group_projection,
        ctx.collapsed_groups,
        edges,
        scrolling_up,
    );
    ctx.columns.request_dimensions(
        ui,
        visible
            .iter()
            .chain(&nearby)
            .filter_map(|&index| items.get(index)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::grouping::NameGroup;

    #[test]
    fn read_ahead_tracks_scroll_direction_and_stops_at_the_listing_edges() {
        let groups = GroupProjection::default();
        let collapsed = FxHashSet::default();
        let next = |rows: &[usize], up| neighbors(rows, 100, &groups, &collapsed, None, up);
        assert_eq!(next(&[1, 2, 3], Some(true)), [0]);
        assert_eq!(next(&[96, 97], Some(false)), [98, 99]);
        assert_eq!(next(&[11, 12], Some(true)), [10, 9, 8, 7, 6, 5, 4, 3]);
        assert_eq!(next(&[0], None), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(next(&[], None).is_empty());
    }

    #[test]
    fn grouped_read_ahead_follows_visual_order_and_skips_collapsed_sections() {
        let section = |name, indices: &[usize]| GroupSection {
            key: GroupKey::Name(name),
            item_indices: indices.into(),
        };
        let groups = GroupProjection {
            sections: vec![
                section(NameGroup::QToZ, &[2, 7]),
                section(NameGroup::IToP, &[4, 6]),
                section(NameGroup::AToH, &[0, 3, 5, 8]),
                section(NameGroup::Digits, &[1]),
            ],
        };
        let collapsed = [GroupKey::Name(NameGroup::IToP)].into_iter().collect();
        let next = |up| {
            neighbors(
                &[3, 5],
                9,
                &groups,
                &collapsed,
                Some(GroupEdges {
                    first: (2, 1),
                    last: (2, 2),
                }),
                up,
            )
        };
        assert_eq!(next(Some(true)), [0, 7, 2]);
        assert_eq!(next(Some(false)), [8, 1]);
        assert_eq!(next(None), [8, 1, 0, 7, 2]);
    }
}
