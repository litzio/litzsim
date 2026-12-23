use super::findings::{self, Finding};
use super::{GRID_PITCH, Layout, Rect, Segment};
use crate::circuit::Document;
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BTreeMap;

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutQuality<'a> {
    pub crossing_count: usize,
    pub bend_count: usize,
    pub wire_length_grid: u64,
    pub net_label_count: usize,
    pub overlap_count: usize,
    pub wire_through_symbol_count: usize,
    pub label_candidates: Vec<LabelCandidate<'a>>,
    pub findings: Vec<Finding<'a>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelCandidate<'a> {
    pub net_id: &'a str,
    pub crossing_count: usize,
    pub wire_length_grid: u64,
}

impl<'a> LayoutQuality<'a> {
    pub(super) fn summarize(
        document: &'a Document,
        layout: &Layout<'a>,
        bend_count: usize,
    ) -> Self {
        let mut nets: BTreeMap<_, (usize, u64)> = BTreeMap::new();
        let mut wire_length_grid = 0;
        let mut wire_through_symbol_count = 0;
        for segment in &layout.segments {
            let [x, y] = segment.from;
            let [to_x, to_y] = segment.to;
            let length = (x.abs_diff(to_x) + y.abs_diff(to_y)) / GRID_PITCH as u64;
            nets.entry(segment.net_id).or_default().1 += length;
            wire_length_grid += length;
            wire_through_symbol_count += layout
                .symbols
                .iter()
                .filter(|symbol| enters_symbol(segment, symbol.bounds))
                .count();
        }
        for jump in &layout.jumps {
            for net in [jump.horizontal_net_id, jump.vertical_net_id] {
                nets.entry(net).or_default().0 += 1;
            }
        }

        let mut label_candidates: Vec<_> = nets
            .into_iter()
            .map(
                |(net_id, (crossing_count, wire_length_grid))| LabelCandidate {
                    net_id,
                    crossing_count,
                    wire_length_grid,
                },
            )
            .collect();
        label_candidates.sort_unstable_by_key(|net| {
            (
                Reverse(net.crossing_count),
                Reverse(net.wire_length_grid),
                net.net_id,
            )
        });
        label_candidates.truncate(8);

        Self {
            crossing_count: layout.jumps.len(),
            bend_count,
            wire_length_grid,
            net_label_count: layout.label_counts.len(),
            overlap_count: layout
                .issues
                .iter()
                .filter(|issue| {
                    issue.code == "overlap"
                        && issue
                            .targets
                            .iter()
                            .all(|target| matches!(target.kind, "symbol" | "label"))
                })
                .count(),
            wire_through_symbol_count,
            label_candidates,
            findings: findings::find(document, layout),
        }
    }
}

fn enters_symbol(segment: &Segment<'_>, bounds: Rect) -> bool {
    let normal = usize::from(segment.from[1] == segment.to[1]);
    let along = 1 - normal;
    let wire = Rect::between(segment.from, segment.to);
    // Terminal and lead-face contact is allowed at the boundary.
    bounds.min[normal] < wire.min[normal]
        && wire.min[normal] < bounds.max[normal]
        && bounds.min[along].max(wire.min[along]) < bounds.max[along].min(wire.max[along])
}
