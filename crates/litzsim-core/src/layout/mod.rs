mod findings;
mod quality;
mod routing;
mod symbols;
pub mod text;

use crate::circuit::timing::{Update, inherited_clocks};
use crate::circuit::{
    BlockClockInput, ClockChoices, Document, Error, LabelWarning, PartKind, PartState,
    RecordQuantity,
};
pub use findings::Finding;
pub use quality::{LabelCandidate, LayoutQuality};
pub use routing::fixed::RouteTree;
pub(crate) use routing::junction::junction_routes;
pub(crate) use routing::repair::Wires;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
pub(crate) use symbols::terminal_name_room;

pub const GRID_PITCH: i64 = 32;
pub const JUMP_RADIUS: i64 = 8;
pub type Point = [i64; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Rect {
    pub min: Point,
    pub max: Point,
}

impl Rect {
    pub(crate) fn between(a: Point, b: Point) -> Self {
        Self {
            min: [a[0].min(b[0]), a[1].min(b[1])],
            max: [a[0].max(b[0]), a[1].max(b[1])],
        }
    }

    pub(crate) fn intersection(self, other: Self) -> Option<Self> {
        let min = [self.min[0].max(other.min[0]), self.min[1].max(other.min[1])];
        let max = [self.max[0].min(other.max[0]), self.max[1].min(other.max[1])];
        (min[0] <= max[0] && min[1] <= max[1]).then_some(Self { min, max })
    }

    pub(crate) fn overlap(self, other: Self) -> Option<Self> {
        self.intersection(other)
            .filter(|rect| rect.min[0] < rect.max[0] && rect.min[1] < rect.max[1])
    }

    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            min: [self.min[0].min(other.min[0]), self.min[1].min(other.min[1])],
            max: [self.max[0].max(other.max[0]), self.max[1].max(other.max[1])],
        }
    }

    pub(crate) fn point(at: Point) -> Self {
        Self::between(at, at)
    }
}

fn scene([x, y]: Point) -> Point {
    [x * GRID_PITCH, y * GRID_PITCH]
}

fn add([x, y]: Point, [dx, dy]: Point) -> Point {
    [x + dx, y + dy]
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout<'a> {
    pub revision: String,
    pub simulation_revision: String,
    #[serde(flatten)]
    pub evaluated: crate::circuit::EvaluatedParameters<'a>,
    pub control_kinds: Vec<&'static str>,
    pub power_switch_kinds: Vec<&'static str>,
    pub fixed_net_ids: BTreeSet<&'a str>,
    pub signal_nets: BTreeSet<&'a str>,
    pub symbols: Vec<Symbol<'a>>,
    pub pins: BTreeMap<String, Pin<'a>>,
    pub segments: Vec<Segment<'a>>,
    pub junctions: Vec<Junction<'a>>,
    pub jumps: Vec<Jump<'a>>,
    pub labels: Vec<Label<'a>>,
    pub issues: Vec<Issue>,
    // Geometry alone cannot identify a pin that coincides with a routed
    // point but could not reach its required waypoint.
    #[serde(skip)]
    unattached: BTreeSet<&'a str>,
    pub quality: LayoutQuality<'a>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) inherited_clocks: BTreeMap<&'a str, Update>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub label_counts: BTreeMap<&'a str, usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub label_groups: Vec<Vec<&'a str>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub label_warnings: Vec<LabelWarning<'a>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Symbol<'a> {
    pub id: &'a str,
    #[serde(rename = "type")]
    pub kind: PartKind,
    pub center: Point,
    pub rotation: i32,
    pub mirror: Option<&'static str>,
    pub bounds: Rect,
    pub strokes: Vec<Stroke>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<PartState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bypass_line: Option<[Point; 2]>,
    pub recordable: &'static [RecordQuantity],
    /// The part kind can show a value label, so showValue applies to it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub value_label: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub always_recorded: Option<RecordQuantity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duty_update_timing: Option<&'static str>,
    /// Text parameters and their allowed values, the default first.
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    pub choices: &'static [(&'static str, &'static [&'static str])],
    /// Units declared by the core for the parameters on this part.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub parameter_units: BTreeMap<&'a str, &'static str>,
    /// Number-array parameters, in editing order. Optional ones may be absent.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub arrays: Vec<&'static str>,
    /// The clock parameter and the modes and references the sheet allows for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock: Option<ClockChoices>,
    /// A block's clock inputs with the PWM each one follows and may follow.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clock_inputs: Vec<BlockClockInput<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_arrow: Option<Arrow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meter_mark: Option<MeterMark<'a>>,
}

#[derive(Debug, Serialize)]
pub struct Arrow {
    pub from: Point,
    pub to: Point,
    pub head: [Point; 2],
}

#[derive(Debug, Serialize)]
pub struct MeterMark<'a> {
    pub at: Point,
    pub text: std::borrow::Cow<'a, str>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Stroke {
    Polyline {
        points: Vec<[i32; 2]>,
        /// Line width when it differs from the usual 2 units.
        #[serde(skip_serializing_if = "Option::is_none")]
        width: Option<u8>,
        /// Fills the closed outline with a light tint under its line.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        tint: bool,
    },
    FilledTriangle {
        points: [[i32; 2]; 3],
    },
    Circle {
        center: [i32; 2],
        radius: i32,
        filled: bool,
    },
    UpperArc {
        center: [i32; 2],
        radii: [i32; 2],
    },
    Cubic {
        points: [[f64; 2]; 4],
        /// Round line ends instead of square ones.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        round: bool,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pin<'a> {
    pub part_id: &'a str,
    pub at: Point,
    pub net_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal_direction: Option<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment<'a> {
    pub from: Point,
    pub to: Point,
    pub net_id: &'a str,
    pub terminals: [&'a str; 2],
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Junction<'a> {
    pub at: Point,
    pub net_id: &'a str,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Jump<'a> {
    pub at: Point,
    pub radius: i64,
    pub horizontal_net_id: &'a str,
    pub vertical_net_id: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Label<'a> {
    pub id: String,
    pub part_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<String>,
    pub kind: LabelKind,
    pub text: String,
    pub bounds: Rect,
    pub metrics: LabelMetrics,
    /// The side of the box the text starts from. Centered text has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<LabelAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rotation: Option<i32>,
}

/// The edge that stays put beside a part, whatever font draws the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LabelAlign {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LabelKind {
    Id,
    Value,
    Terminal,
    Polarity,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelMetrics {
    pub line_height: i64,
    pub font_size: i64,
    pub font_weight: u16,
    pub padding: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub code: &'static str,
    pub targets: [Target; 2],
    pub area: Rect,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Target {
    pub kind: &'static str,
    pub id: String,
}

impl Target {
    fn new(kind: &'static str, id: &str) -> Self {
        Self {
            kind,
            id: id.into(),
        }
    }
}

/// Direction in which a terminal's lead leaves its symbol. A terminal off both
/// axes of the symbol has its lead along the symbol's x axis.
fn lead_direction(symbol: &Symbol<'_>, pin: Point) -> Point {
    let mut direction = [pin[0] - symbol.center[0], pin[1] - symbol.center[1]];
    if direction[0] != 0 && direction[1] != 0 {
        direction[usize::from(symbol.rotation % 180 == 0)] = 0;
    }
    direction
}

struct Obstacle<'a> {
    target: Target,
    bounds: Rect,
    symbol: Option<(&'a str, Point)>,
    terminal_face_is_clear: bool,
    /// The input side of a rectangular sum with a blank output row. Its leads
    /// are perpendicular to that side, though none sits in the middle.
    split_input_face: bool,
}

/// Compute the schematic from the normalized document, in scene units.
pub fn layout(document: &Document) -> Result<Layout<'_>, Error> {
    layout_with_routes(document, &document.circuit().routes)
}

/// Preview fixed file nets in memory. Invalid trees fail before routing.
/// Geometric conflicts keep both targets and their area as `routeConflict`
/// issues so a caller can reject the change and display the offending wires.
pub fn layout_with_routes<'a>(
    document: &'a Document,
    routes: &BTreeMap<String, RouteTree>,
) -> Result<Layout<'a>, Error> {
    Ok(layout_and_grid(document, routes)?.0)
}

pub(crate) fn layout_and_grid<'a>(
    document: &'a Document,
    routes: &BTreeMap<String, RouteTree>,
) -> Result<(Layout<'a>, routing::Grid), Error> {
    let (mut result, obstacles, fixed_turns) = prepare(document, routes)?;
    let (turns, grid) = routing::route(document, &obstacles, &mut result, routes, None);
    result.quality = LayoutQuality::summarize(document, &result, turns + fixed_turns);
    Ok((result, grid))
}

fn prepare<'a>(
    document: &'a Document,
    routes: &BTreeMap<String, RouteTree>,
) -> Result<(Layout<'a>, Vec<Obstacle<'a>>, usize), Error> {
    // Clock inference can expand even unwired blocks in a pending edit.
    let circuit = document.numeric().circuit();
    for (id, part) in &circuit.parts {
        if part.kind() == PartKind::Subcircuit && part.block.is_none() {
            return Err(Error::missing_block_definition(id));
        }
    }
    let mut connections = document.circuit().try_connections()?;
    let signal_nets = connections.signal_nets().collect();
    let inherited_clocks =
        inherited_clocks(document.numeric(), &connections, true).unwrap_or_default();
    let label_counts = std::mem::take(&mut connections.label_counts);
    let label_groups = std::mem::take(&mut connections.label_groups);
    let inspection = document.inspect_with_connections(connections);
    let (control_kinds, power_switch_kinds) = symbols::library_kinds();
    let mut result = Layout {
        revision: inspection.revision,
        simulation_revision: inspection.simulation_revision,
        evaluated: inspection.evaluated,
        control_kinds,
        power_switch_kinds,
        fixed_net_ids: BTreeSet::new(),
        signal_nets,
        symbols: Vec::new(),
        pins: BTreeMap::new(),
        labels: Vec::new(),
        segments: Vec::new(),
        junctions: Vec::new(),
        jumps: Vec::new(),
        issues: Vec::new(),
        unattached: BTreeSet::new(),
        quality: LayoutQuality::default(),
        inherited_clocks,
        label_counts,
        label_groups,
        label_warnings: inspection.label_warnings,
    };

    let clock_targets = circuit.clock_targets();
    let mut captions = Vec::new();
    let mut split_sums = BTreeSet::new();
    for part in document.layout_parts() {
        let measurement = inspection
            .measurements
            .get(part.id)
            .map(|info| &info.measurement);
        let id = part.id;
        if part
            .input_list
            .as_ref()
            .is_some_and(|list| list.splits_sum())
        {
            split_sums.insert(id);
        }
        let (mut symbol, labels) = symbols::geometry(part, measurement);
        symbol.clock = circuit.clock_choices(id, &clock_targets);
        symbol.clock_inputs = circuit.block_clock_inputs(id, &clock_targets);
        for (pin, _, kind) in document.circuit().parts[symbol.id].pins() {
            let id = format!("{}.{pin}", symbol.id);
            let at = scene(inspection.pin_positions[&id]);
            let net_id = inspection.pin_nets[&id];
            let signal_direction = match kind {
                crate::circuit::PinKind::Electrical => None,
                crate::circuit::PinKind::SignalInput => Some("input"),
                crate::circuit::PinKind::SignalOutput => Some("output"),
                crate::circuit::PinKind::VoltageProbe | crate::circuit::PinKind::NetLabel => net_id
                    .filter(|net| result.signal_nets.contains(net))
                    .map(|_| "input"),
            };
            result.pins.insert(
                id,
                Pin {
                    part_id: symbol.id,
                    at,
                    net_id,
                    signal_direction,
                },
            );
        }
        result.symbols.push(symbol);
        captions.extend(labels);
    }
    let mut obstacles: Vec<_> = result
        .symbols
        .iter()
        .map(|symbol| Obstacle {
            target: Target::new("symbol", symbol.id),
            bounds: symbol.bounds,
            symbol: Some((symbol.id, symbol.center)),
            terminal_face_is_clear: symbol.kind != PartKind::Label,
            split_input_face: split_sums.contains(symbol.id),
        })
        .collect();
    let mut fixed_turns = 0;
    for (id, tree) in routes {
        let (net, terminals) = document
            .layout_nets()
            .get_key_value(id)
            .ok_or_else(|| Error::invalid(id, format!("routes.{id} has no matching file net")))?;
        let tree = tree.normalized(net, terminals, &inspection.pin_positions)?;
        result.fixed_net_ids.insert(net);
        fixed_turns += routing::fixed::draw_fixed(net, terminals, &tree, &mut result);
    }
    let reserved = routing::fixed::label_clearance(&result.segments);
    result.labels = symbols::place_labels(
        captions,
        &result.symbols,
        &result.pins,
        &reserved,
        &mut obstacles,
        &mut result.issues,
    );
    for (i, a) in obstacles.iter().enumerate() {
        for b in &obstacles[i + 1..] {
            let contact = if a.symbol.is_some() && b.symbol.is_some() {
                a.bounds.overlap(b.bounds)
            } else {
                a.bounds.intersection(b.bounds)
            };
            if let Some(area) = contact {
                result.issues.push(Issue {
                    code: "overlap",
                    targets: [a.target.clone(), b.target.clone()],
                    area,
                });
            }
        }
    }
    Ok((result, obstacles, fixed_turns))
}

impl Layout<'_> {
    // An unconnected part can add search rows and columns even far from the
    // wires. Replay the old sheet on that exact grid, without the new
    // obstacles. An add preserves every net, so the unattached pins identify
    // all missing branches, including ones outside the first reported net.
    pub(crate) fn same_failures_without_part(
        &self,
        before: &Document,
        old: &Layout<'_>,
        grid: routing::Grid,
    ) -> Result<bool, Error> {
        if self.unattached.is_empty() || self.unattached.len() > old.unattached.len() {
            return Ok(false);
        }
        let routes = &before.circuit().routes;
        let (mut trial, obstacles, _) = prepare(before, routes)?;
        routing::route(before, &obstacles, &mut trial, routes, Some(grid));
        Ok(trial.unattached == self.unattached)
    }

    // Only endpoints on the same file net meet. Turns, junctions and
    // attached terminals are explicit endpoints in both kinds of routing.
    pub(crate) fn pin_components(&self) -> BTreeMap<&str, usize> {
        let mut edges = BTreeMap::new();
        for s in &self.segments {
            edges
                .entry((s.net_id, s.from))
                .or_insert_with(Vec::new)
                .push(s.to);
            edges
                .entry((s.net_id, s.to))
                .or_insert_with(Vec::new)
                .push(s.from);
        }
        let mut visited = BTreeMap::new();
        let mut components = BTreeMap::new();
        for (index, (id, pin)) in self.pins.iter().enumerate() {
            let Some(net) = pin.net_id else { continue };
            let node = (net, pin.at);
            let component = if self.unattached.contains(id.as_str()) {
                index
            } else if let Some(&group) = visited.get(&node) {
                group
            } else {
                let mut stack = vec![pin.at];
                while let Some(point) = stack.pop() {
                    if visited.insert((net, point), index).is_none()
                        && let Some(adjacent) = edges.remove(&(net, point))
                    {
                        stack.extend(adjacent);
                    }
                }
                index
            };
            components.insert(id.as_str(), component);
        }
        components
    }

    pub(crate) fn select_segment(
        &self,
        terminals: &[String; 2],
        from: Point,
        to: Point,
    ) -> Result<usize, Error> {
        let Some(cut) = self.segments.iter().position(|segment| {
            segment.from == from
                && segment.to == to
                && segment.terminals == [&terminals[0], &terminals[1]]
        }) else {
            return Err(Error::invalid(
                &terminals[1],
                "no segment with these terminals and endpoints in the current layout",
            ));
        };
        let net = self.segments[cut].net_id;
        if let Some(issue) = self.issues.iter().find(|issue| {
            issue.code == "routeConflict"
                && issue.area.intersection(Rect::between(from, to)).is_some()
        }) {
            return Err(Error::invalid(
                net,
                format!(
                    "Route conflict at {:?}..{:?}. Use clearNetRoute on {} first",
                    issue.area.min, issue.area.max, issue.targets[0].id
                ),
            )
            .in_scene(issue.area));
        }
        Ok(cut)
    }

    pub(crate) fn can_attach(&self, segment: &Segment, at: Point) -> bool {
        Rect::between(segment.from, segment.to)
            .intersection(Rect::point(at))
            .is_some()
            && !self.jumps.iter().any(|jump| jump.at == at)
    }

    pub(crate) fn net_wires(&self, net: &str, pins: &[String]) -> Result<Wires, Error> {
        let mut wires = Wires::default();
        for p in pins {
            let at = self.pins[p].at;
            if self.unattached.contains(p.as_str()) {
                return Err(Error::invalid(
                    net,
                    format!(
                        "Incomplete automatic branch {net} {p} at {at:?} (scene). Supply a complete setNetRoute first"
                    ),
                ).in_scene(Rect::point(at)));
            }
            wires.pins.insert(p.clone(), at);
        }
        wires.edges.extend(
            self.segments
                .iter()
                .filter(|s| s.net_id == net)
                .map(|s| [s.from, s.to]),
        );
        Ok(wires)
    }
}

/// Split a net at one routed segment of this document's layout. Returns the
/// net and, in file order, its terminals on the `terminals[1]` (`to`) side.
/// Terminals whose branch failed to route stay on the `terminals[0]` side.
pub(crate) fn branch_cut(
    document: &Document,
    terminals: &[String; 2],
    from: Point,
    to: Point,
) -> Result<(String, Vec<String>), Error> {
    let result = layout(document)?;
    let cut = result.select_segment(terminals, from, to)?;
    let net = result.segments[cut].net_id;
    let mut far = BTreeSet::from([to]);
    let mut grown = true;
    while grown {
        grown = false;
        for (index, segment) in result.segments.iter().enumerate() {
            if index != cut
                && segment.net_id == net
                && far.contains(&segment.from) != far.contains(&segment.to)
            {
                far.extend([segment.from, segment.to]);
                grown = true;
            }
        }
    }
    let pins: Vec<String> = document.layout_nets()[net]
        .iter()
        .filter(|pin| {
            !result.unattached.contains(pin.as_str()) && far.contains(&result.pins[pin.as_str()].at)
        })
        .cloned()
        .collect();
    debug_assert!(pins.contains(&terminals[1]) && !pins.contains(&terminals[0]));
    Ok((net.to_owned(), pins))
}

/// The text that sizes a tag's body: a net label's name or a port's own name.
fn tag_text<'a>(
    kind: PartKind,
    id: &'a str,
    parameters: &'a BTreeMap<String, serde_json::Value>,
) -> Option<&'a str> {
    match kind {
        PartKind::Label => Some(parameters["text"].as_str().expect("validated label")),
        PartKind::Port | PartKind::InputPort | PartKind::OutputPort => Some(id),
        _ => None,
    }
}

/// A part's drawn box in scene units: its body and leads without captions.
/// A net label and a port draw their name inside the body, so `id` sizes a port.
pub(crate) fn symbol_box(
    id: &str,
    part: &crate::circuit::Part,
    placement: crate::circuit::Placement,
) -> Rect {
    let kind = part.kind();
    symbols::ink_bounds(
        kind,
        placement,
        part.input_list().as_ref(),
        part.input_count().or(part.phase_shift_legs()),
        tag_text(kind, id, &part.parameters),
        crate::circuit::zero_pin_enabled(&part.parameters),
        part.block.as_deref(),
    )
    .reduce(Rect::union)
    .expect("every symbol has a stroke")
}

pub(crate) fn series_part_overlap<'a>(
    document: &'a Document,
    kind: PartKind,
    placement: crate::circuit::Placement,
    endpoints: [Point; 2],
) -> Option<&'a str> {
    let inserted: Vec<_> =
        symbols::ink_bounds(kind, placement, None, None, None, false, None).collect();
    document
        .layout_parts()
        .find(|part| {
            symbols::ink_bounds(
                part.kind,
                part.placement,
                part.input_list.as_ref(),
                part.input_count.or(part.phase_shift_legs),
                tag_text(part.kind, part.id, part.parameters),
                crate::circuit::zero_pin_enabled(part.parameters),
                part.block,
            )
            .any(|neighbor| {
                inserted.iter().any(|&stroke| {
                    // A lead may meet its neighbor at the end of the cut.
                    stroke.intersection(neighbor).is_some_and(|contact| {
                        contact.min != contact.max || !endpoints.contains(&contact.min)
                    })
                })
            })
        })
        .map(|part| part.id)
}

#[cfg(test)]
mod tests;
