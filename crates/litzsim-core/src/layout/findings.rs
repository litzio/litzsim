//! Places worth rearranging, for the CLI and the assistant. The limits come
//! from drawings the owner arranged by hand; docs/layout.md explains them.

use super::{GRID_PITCH, LabelKind, Layout, Point, Rect, Segment, Symbol, lead_direction};
use crate::circuit::{Document, PartKind};
use serde::Serialize;
use std::collections::BTreeMap;

/// Longest straight signal wire that needs no reason, in grid steps.
const NEAR: i64 = 3;
/// A symbol within this many rows (or columns) of a wire can be its reason.
const BESIDE: i64 = 6;
/// Largest offset read as "meant to be on one line".
const SLIGHT: i64 = 2;

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding<'a> {
    pub code: &'static str,
    pub net_id: &'a str,
    /// The terminal at each end, or one reached through that end's junction.
    pub pins: [&'a str; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_grid: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bend_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset_grid: Option<i64>,
}

impl<'a> Finding<'a> {
    fn new(code: &'static str, net_id: &'a str, pins: [&'a str; 2]) -> Self {
        Self {
            code,
            net_id,
            pins,
            length_grid: None,
            bend_count: None,
            offset_grid: None,
        }
    }
}

/// A wire between two terminals or junctions, with its corners in between.
struct Branch<'a> {
    path: Vec<Point>,
    pins: [&'a str; 2],
    at_pin: [bool; 2],
}

struct Drawing<'l, 'a> {
    layout: &'l Layout<'a>,
    symbols: BTreeMap<&'a str, &'l Symbol<'a>>,
    /// Each part's symbol joined with its name and value captions.
    captioned: BTreeMap<&'a str, Rect>,
    /// Terminal IDs by file net and position.
    terminals: BTreeMap<(&'a str, Point), &'a str>,
    wires: BTreeMap<&'a str, Vec<&'l Segment<'a>>>,
}

pub(super) fn find<'a>(document: &'a Document, layout: &Layout<'a>) -> Vec<Finding<'a>> {
    let mut drawing = Drawing {
        layout,
        symbols: layout.symbols.iter().map(|s| (s.id, s)).collect(),
        captioned: layout.symbols.iter().map(|s| (s.id, s.bounds)).collect(),
        terminals: BTreeMap::new(),
        wires: BTreeMap::new(),
    };
    for label in &layout.labels {
        if matches!(label.kind, LabelKind::Id | LabelKind::Value)
            && let Some(bounds) = drawing.captioned.get_mut(label.part_id)
        {
            *bounds = bounds.union(label.bounds);
        }
    }
    for (net, pins) in document.layout_nets() {
        for pin in pins {
            let at = layout.pins[pin].at;
            drawing.terminals.entry((net, at)).or_insert(pin);
        }
    }
    for wire in &layout.segments {
        drawing.wires.entry(wire.net_id).or_default().push(wire);
    }
    let mut findings = Vec::new();
    for (&net, wires) in &drawing.wires {
        if layout.signal_nets.contains(net) {
            let two_pins = document.layout_nets()[net].len() == 2;
            let branches = drawing.branches(net);
            findings.extend(
                branches
                    .iter()
                    .filter_map(|branch| drawing.signal_finding(net, branch, two_pins)),
            );
        } else {
            findings.extend(wires.iter().filter_map(|wire| drawing.rail_step(wire)));
        }
    }
    findings
}

fn part_of(pin: &str) -> &str {
    pin.rsplit_once('.').map_or(pin, |(part, _)| part)
}

/// The end of `wire` away from `at`, when `at` is one of its ends.
fn far_end(wire: &Segment<'_>, at: Point) -> Option<Point> {
    if wire.from == at {
        Some(wire.to)
    } else {
        (wire.to == at).then_some(wire.from)
    }
}

/// Append a point, dropping the previous one when it is not a corner.
fn extend(path: &mut Vec<Point>, at: Point) {
    if let [.., a, b] = path[..]
        && ((a[0] == b[0] && b[0] == at[0]) || (a[1] == b[1] && b[1] == at[1]))
    {
        path.pop();
    }
    path.push(at);
}

impl<'a> Drawing<'_, 'a> {
    /// The direction in which a wire leaves a terminal straight.
    fn outward(&self, symbol: &Symbol<'_>, at: Point) -> Point {
        if symbol.kind == PartKind::Label {
            // The tag extends from the terminal in the middle of its flat face.
            let Rect { min, max } = symbol.bounds;
            return [0, 1]
                .map(|axis| i64::from(at[axis] >= max[axis]) - i64::from(at[axis] <= min[axis]));
        }
        lead_direction(symbol, at).map(i64::signum)
    }

    /// The wire with a piece of the lead at each terminal it ends on, so that a
    /// turn right at a terminal counts as the corner it looks like. A terminal
    /// with more wires is a tap on a wire that may well leave it straight.
    fn with_leads(&self, net: &'a str, branch: &Branch<'a>) -> Vec<Point> {
        let inside = |end: usize, at: Point| {
            let only = self.wires_at(net, at) == 1;
            (branch.at_pin[end] && only).then(|| {
                let out = self.outward(self.symbols[part_of(branch.pins[end])], at);
                [at[0] - out[0], at[1] - out[1]]
            })
        };
        let first = inside(0, branch.path[0]);
        let last = inside(1, *branch.path.last().unwrap());
        let mut path = Vec::new();
        for at in first
            .into_iter()
            .chain(branch.path.iter().copied())
            .chain(last)
        {
            extend(&mut path, at);
        }
        path
    }

    /// Terminals, junctions and loose ends. Other points are corners or
    /// collinear waypoints.
    fn is_node(&self, net: &'a str, at: Point) -> bool {
        self.terminals.contains_key(&(net, at)) || self.wires_at(net, at) != 2
    }

    fn wires_at(&self, net: &'a str, at: Point) -> usize {
        self.wires[net]
            .iter()
            .filter(|wire| far_end(wire, at).is_some())
            .count()
    }

    fn branches(&self, net: &'a str) -> Vec<Branch<'a>> {
        let wires = &self.wires[net];
        let mut used = vec![false; wires.len()];
        let mut branches = Vec::new();
        for first in 0..wires.len() {
            for start in [wires[first].from, wires[first].to] {
                if used[first] || !self.is_node(net, start) {
                    continue;
                }
                let mut path = vec![start];
                let mut wire = first;
                let (mut at, mut last);
                loop {
                    used[wire] = true;
                    at = far_end(wires[wire], *path.last().unwrap()).unwrap();
                    last = wire;
                    extend(&mut path, at);
                    if self.is_node(net, at) {
                        break;
                    }
                    let Some(next) =
                        (0..wires.len()).find(|&i| !used[i] && far_end(wires[i], at).is_some())
                    else {
                        break;
                    };
                    wire = next;
                }
                let end = |point: Point, wire: &Segment<'a>| {
                    self.terminals
                        .get(&(net, point))
                        .copied()
                        .unwrap_or(wire.terminals[usize::from(wire.to == point)])
                };
                branches.push(Branch {
                    pins: [end(start, wires[first]), end(at, wires[last])],
                    at_pin: [start, at].map(|p| self.terminals.contains_key(&(net, p))),
                    path,
                });
            }
        }
        branches
    }

    fn signal_finding(
        &self,
        net: &'a str,
        branch: &Branch<'a>,
        two_pins: bool,
    ) -> Option<Finding<'a>> {
        let ends = || branch.pins.into_iter().zip(branch.at_pin);
        let to_label =
            ends().any(|(pin, here)| here && self.symbols[part_of(pin)].kind == PartKind::Label);
        let finding = |code| Finding::new(code, net, branch.pins);
        let path = self.with_leads(net, branch);
        let bends = path.len() - 2;
        match path[..] {
            [_, _] if two_pins || to_label => {
                let length = self.loose_length(branch, branch.path[0], branch.path[1])?;
                Some(Finding {
                    length_grid: Some(length),
                    ..finding("farApart")
                })
            }
            _ if to_label && bends >= 2 => Some(Finding {
                bend_count: Some(bends),
                ..finding("labelDetour")
            }),
            [a, b, c, d] if !to_label => {
                let along = usize::from(a[0] == b[0]);
                let offset = (a[1 - along] - d[1 - along]).abs() / GRID_PITCH;
                let onward = (b[along] - a[along]).signum() == (d[along] - c[along]).signum();
                let held = (0..2).any(|end| {
                    let far = [d, a][end];
                    branch.at_pin[end] && self.is_held(branch.pins[end], far)
                });
                (onward && offset <= SLIGHT && !held).then(|| Finding {
                    offset_grid: Some(offset),
                    ..finding("jog")
                })
            }
            _ => None,
        }
    }

    /// The length of a straight wire that could be shortened without taking
    /// room from neighbors, crossing wires or the parts' captions.
    fn loose_length(&self, branch: &Branch<'a>, a: Point, b: Point) -> Option<i64> {
        let along = usize::from(a[0] == b[0]);
        let across = 1 - along;
        let [start, end] = [a[along].min(b[along]), a[along].max(b[along])];
        let length = end - start;
        let own = branch.pins.map(part_of);
        let mut beside: Vec<_> = self
            .layout
            .symbols
            .iter()
            .filter(|symbol| {
                !own.contains(&symbol.id)
                    && (symbol.center[across] - a[across]).abs() <= BESIDE * GRID_PITCH
                    && symbol.bounds.min[along] < end
                    && symbol.bounds.max[along] > start
            })
            .map(|symbol| {
                [
                    (symbol.bounds.min[along] - GRID_PITCH).max(start),
                    (symbol.bounds.max[along] + GRID_PITCH).min(end),
                ]
            })
            .collect();
        beside.sort_unstable();
        let mut free = length;
        let mut covered = start;
        for [from, to] in beside {
            free -= (to - from.max(covered)).max(0);
            covered = covered.max(to);
        }
        let wire = Rect::between(a, b);
        free -= GRID_PITCH
            * self
                .layout
                .jumps
                .iter()
                .filter(|jump| wire.intersection(Rect::point(jump.at)).is_some())
                .count() as i64;
        if free <= NEAR * GRID_PITCH {
            return None;
        }
        if branch.at_pin == [true; 2] {
            let [low, high] = if a[along] < b[along] {
                own
            } else {
                [own[1], own[0]]
            };
            let gap = self.captioned[high].min[along] - self.captioned[low].max[along];
            // Moving one step closer must leave a step between the captions.
            if gap < 2 * GRID_PITCH {
                return None;
            }
        }
        Some(length / GRID_PITCH)
    }

    /// The wired terminals beside `pin` on the same side of its part.
    fn siblings(&self, pin: &str) -> impl Iterator<Item = (&'a str, Point, Point)> {
        let symbol = self.symbols[part_of(pin)];
        let here = self.outward(symbol, self.layout.pins[pin].at);
        self.layout
            .pins
            .iter()
            .filter(move |(id, sibling)| {
                *id != pin
                    && sibling.part_id == symbol.id
                    && self.outward(symbol, sibling.at) == here
            })
            .filter_map(move |(_, sibling)| Some((sibling.net_id?, sibling.at, here)))
    }

    /// Whether a wire leaves `at` along the lead and, with `whole`, runs
    /// straight on to its next terminal or junction.
    fn leaves_straight(&self, net: &'a str, at: Point, out: Point, whole: bool) -> bool {
        self.wires.get(net).is_some_and(|wires| {
            wires.iter().any(|wire| {
                far_end(wire, at).is_some_and(|far| {
                    [far[0] - at[0], far[1] - at[1]].map(i64::signum) == out
                        && (!whole || self.is_node(net, far))
                })
            })
        })
    }

    /// Straightening this wire would bend the one beside it: that one is
    /// already straight, or the two spread evenly around a pair of inputs
    /// that are closer together than two rows of blocks.
    fn is_held(&self, pin: &str, far: Point) -> bool {
        let at = self.layout.pins[pin].at;
        self.siblings(pin).any(|(net, beside, out)| {
            let across = usize::from(out[0] != 0);
            let mut others = self
                .terminals
                .range((net, [i64::MIN; 2])..=(net, [i64::MAX; 2]))
                .map(|((_, point), _)| *point)
                .filter(|point| *point != beside);
            let mirrored = matches!(
                (others.next(), others.next()),
                (Some(other), None) if other[across] - beside[across] == at[across] - far[across]
            );
            mirrored || self.leaves_straight(net, beside, out, true)
        })
    }

    /// A short vertical piece that shifts a power rail to another row.
    fn rail_step(&self, wire: &Segment<'a>) -> Option<Finding<'a>> {
        let offset = (wire.from[1] - wire.to[1]).abs() / GRID_PITCH;
        if wire.from[0] != wire.to[0] || offset > SLIGHT {
            return None;
        }
        for end in [wire.from, wire.to] {
            let row = self.row_pins(wire.net_id, end)?;
            // A row that only serves one terminal is there because the
            // part's other terminal on that side sits on its own rail.
            if let [pin] = row[..]
                && self
                    .siblings(pin)
                    .any(|(net, at, out)| self.leaves_straight(net, at, out, false))
            {
                return None;
            }
        }
        Some(Finding {
            offset_grid: Some(offset),
            ..Finding::new("railStep", wire.net_id, wire.terminals)
        })
    }

    /// Terminals on the horizontal run through `at`, or `None` without a run.
    fn row_pins(&self, net: &'a str, at: Point) -> Option<Vec<&'a str>> {
        let mut points = vec![at];
        let mut next = 0;
        while next < points.len() {
            for wire in &self.wires[net] {
                if let Some(far) = far_end(wire, points[next])
                    && far[1] == at[1]
                    && !points.contains(&far)
                {
                    points.push(far);
                }
            }
            next += 1;
        }
        (points.len() > 1).then(|| {
            points
                .iter()
                .filter_map(|&point| self.terminals.get(&(net, point)).copied())
                .collect()
        })
    }
}
