mod direct;
pub(super) mod fixed;
pub(super) mod junction;
pub(super) mod repair;

use super::{
    GRID_PITCH, Issue, JUMP_RADIUS, Jump, Junction, Layout, Obstacle, Pin, Point, Rect, RouteTree,
    Segment, Target, add, lead_direction, scene,
};
use crate::circuit::{Document, PartKind};
use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    fn between(a: Point, b: Point) -> Self {
        if a[1] == b[1] {
            Self::Horizontal
        } else {
            Self::Vertical
        }
    }
}

type Tree = BTreeMap<Point, Vec<Point>>;
type GridPins<'a> = BTreeMap<Point, Vec<(&'a str, &'a Pin<'a>)>>;
type State = (Point, Option<Axis>);
// Weighted bends (lead departures and retry crossings included), wire turns, length.
type Cost = (usize, usize, i64);

// Search a grid of representative rows and columns rather than stepping over
// every empty cell between distant terminals. The steps still follow the grid.
#[derive(Default, PartialEq)]
pub(crate) struct Grid {
    x: Vec<i64>,
    y: Vec<i64>,
}

impl Grid {
    fn new(points: impl Iterator<Item = Point>, boxes: &[Obstacle<'_>]) -> Self {
        let mut grid = Self::default();
        for [x, y] in points {
            grid.x.extend([x - GRID_PITCH, x, x + GRID_PITCH]);
            grid.y.extend([y - GRID_PITCH, y, y + GRID_PITCH]);
        }
        for obstacle in boxes {
            let Rect { min, max } = obstacle.bounds;
            let before = |n: i64| (n - 1).div_euclid(GRID_PITCH) * GRID_PITCH;
            let after = |n: i64| (n.div_euclid(GRID_PITCH) + 1) * GRID_PITCH;
            grid.x.extend([before(min[0]), after(max[0])]);
            grid.y.extend([before(min[1]), after(max[1])]);
        }
        grid.x.sort_unstable();
        grid.x.dedup();
        grid.y.sort_unstable();
        grid.y.dedup();
        grid
    }

    fn neighbors(&self, [x, y]: Point) -> impl Iterator<Item = Point> {
        let column = self.x.binary_search(&x).expect("routing column");
        let row = self.y.binary_search(&y).expect("routing row");
        [
            self.x.get(column + 1).map(|&next| [next, y]),
            self.y.get(row + 1).map(|&next| [x, next]),
            column.checked_sub(1).map(|i| [self.x[i], y]),
            row.checked_sub(1).map(|i| [x, self.y[i]]),
        ]
        .into_iter()
        .flatten()
    }
}

#[derive(Clone, Copy)]
struct Occupied<'a> {
    net: &'a str,
    // Only a clear straight run may be crossed by a later path.
    crossable: Option<Axis>,
}

struct Board<'a, 'b> {
    grid: Grid,
    obstacles: &'b [Obstacle<'a>],
    pins: GridPins<'b>,
    bends: BTreeMap<Point, BTreeSet<&'a str>>,
    // Lead axes of the terminals at each point.
    leads: BTreeMap<Point, Vec<Axis>>,
    wires: BTreeMap<Point, Occupied<'a>>,
    crossing_cost: usize,
    // Required paths keep their own per-path limit. Optional paths also
    // share a sheet-wide allowance for rail comparisons and rerouting.
    extra_left: Cell<usize>,
    optional: bool,
    #[cfg(test)]
    expanded: Cell<usize>,
}

fn jump_envelope(point: Point) -> Rect {
    let rim = JUMP_RADIUS + 4;
    Rect::between(add(point, [-rim, -rim]), add(point, [rim, 4]))
}

fn distance(a: Point, b: Point) -> i64 {
    (a[0] - b[0]).abs() + (a[1] - b[1]).abs()
}

// Exact cost of the best unobstructed path: the incoming axis is preserved,
// and leaving `lead` or meeting the goal's lead crosswise counts as a bend.
fn estimate(
    (point, previous_axis): State,
    lead: Option<Axis>,
    goal: Point,
    across: [bool; 2],
) -> Cost {
    if point == goal {
        return (0, 0, 0);
    }
    let away = [point[0] != goal[0], point[1] != goal[1]];
    let axes = [Axis::Horizontal, Axis::Vertical];
    let (bends, turns) = axes
        .into_iter()
        .flat_map(|first| axes.map(|last| (first, last)))
        .map(|(first, last)| {
            let turns = match (first == last, away[1 - first as usize]) {
                (true, false) => 0,
                (true, true) => 2,
                (false, _) if away[0] && away[1] => 1,
                (false, _) => 3,
            } + usize::from(previous_axis.is_some_and(|axis| axis != first));
            let bends = turns
                + usize::from(lead.is_some_and(|axis| axis != first))
                + usize::from(across[last as usize]);
            (bends, turns)
        })
        .min()
        .unwrap();
    (bends, turns, distance(point, goal))
}

impl Board<'_, '_> {
    fn path(
        &self,
        net: &str,
        start: Point,
        incoming_axis: Option<Axis>,
        lead: Option<Axis>,
        goals: &BTreeSet<Point>,
        avoid: &BTreeSet<Point>,
    ) -> Option<Vec<Point>> {
        self.search(net, (start, None), incoming_axis, lead, goals, avoid)
            .map(|(_, path)| path)
    }

    fn search(
        &self,
        net: &str,
        (start, first_step): (Point, Option<Point>),
        incoming_axis: Option<Axis>,
        lead: Option<Axis>,
        goals: &BTreeSet<Point>,
        avoid: &BTreeSet<Point>,
    ) -> Option<(Cost, Vec<Point>)> {
        if self.wires.contains_key(&start) || !self.allows_node(net, start, true) {
            return None;
        }
        // A goal that no wire of this net may end on can never be reached;
        // searching for it would visit every free grid point before failing.
        // Each remaining goal carries the axes that cross its terminal lead.
        let goals: Vec<(Point, [bool; 2])> = goals
            .iter()
            .filter(|goal| !self.wires.contains_key(*goal) && self.allows_node(net, **goal, true))
            .map(|&goal| {
                let across =
                    [Axis::Horizontal, Axis::Vertical].map(|axis| self.across_lead(goal, axis));
                (goal, across)
            })
            .collect();
        // Nor can a goal that no free point beside it may step onto, as
        // when parts box a terminal in. An optional search still spends
        // its allowance there, so later comparisons try what they did.
        let enters = |&(goal, _): &(Point, _)| {
            goal == start
                || self.grid.neighbors(goal).any(|from| {
                    (from == start || !avoid.contains(&from) && self.allows_node(net, from, false))
                        && self.allows_edge(from, goal, Axis::between(from, goal))
                })
        };
        if goals.is_empty() || !self.optional && !goals.iter().any(enters) {
            return None;
        }
        let goal_at = |point: Point| {
            goals
                .binary_search_by_key(&point, |&(goal, _)| goal)
                .ok()
                .map(|i| goals[i].1)
        };
        let lower_bound = |state: State| {
            let lead = lead.filter(|_| state.0 == start);
            goals
                .iter()
                .map(|&(goal, across)| estimate(state, lead, goal, across))
                .min()
                .unwrap()
        };
        let initial = (start, incoming_axis);
        let start_cost: Cost = (0, 0, 0);
        let mut best = HashMap::from([(initial, (start_cost, None))]);
        let mut queue = BinaryHeap::new();
        let mut sequence = 0;
        let initial_bound = lower_bound(initial);
        queue.push(Reverse((
            initial_bound,
            initial_bound,
            sequence,
            start_cost,
            initial,
        )));

        // Keep a heavily obstructed edit from searching the full Cartesian grid.
        let mut expanded = 0;
        while let Some(Reverse((_, _, _, cost, state @ (point, previous_axis)))) = queue.pop() {
            if best[&state].0 != cost {
                continue;
            }
            if goal_at(point).is_some() {
                let mut path = vec![point];
                let mut current = state;
                while let Some(parent) = best[&current].1 {
                    current = parent;
                    path.push(current.0);
                }
                path.reverse();
                return Some((cost, path));
            }
            if expanded == MAX_EXPANDED {
                break;
            }
            if self.optional {
                self.extra_left.set(self.extra_left.get().checked_sub(1)?);
            }
            expanded += 1;
            #[cfg(test)]
            self.expanded.set(self.expanded.get() + 1);
            for next in self.grid.neighbors(point) {
                let goal = goal_at(next);
                let axis = Axis::between(point, next);
                if (point == start && first_step.is_some_and(|first| next != first))
                    || next == start
                    || (goal.is_none()
                        && (avoid.contains(&next) || !self.allows_node(net, next, false)))
                    || !self.allows_edge(point, next, axis)
                {
                    continue;
                }
                let next_state = (next, Some(axis));
                let turn = usize::from(previous_axis.is_some_and(|prev| prev != axis));
                // Leaving or meeting a terminal across its lead looks like a
                // bend at the terminal.
                let across = usize::from(point == start && lead.is_some_and(|lead| lead != axis))
                    + usize::from(goal.is_some_and(|across| across[axis as usize]));
                // Each crossed grid point is entered once. Both incident
                // edges must be perpendicular to the occupied straight run.
                let next_cost = (
                    cost.0
                        + turn
                        + across
                        + if self.crossing_cost > 0 && self.wires.contains_key(&next) {
                            self.crossing_cost
                        } else {
                            0
                        },
                    cost.1 + turn,
                    cost.2 + distance(point, next),
                );
                if best
                    .get(&next_state)
                    .is_some_and(|(old, _)| *old <= next_cost)
                {
                    continue;
                }
                best.insert(next_state, (next_cost, Some(state)));
                let bound = lower_bound(next_state);
                sequence += 1;
                queue.push(Reverse((
                    (
                        next_cost.0 + bound.0,
                        next_cost.1 + bound.1,
                        next_cost.2 + bound.2,
                    ),
                    bound,
                    sequence,
                    next_cost,
                    next_state,
                )));
            }
        }
        None
    }

    fn across_lead(&self, point: Point, axis: Axis) -> bool {
        self.leads
            .get(&point)
            .is_some_and(|leads| !leads.contains(&axis))
    }

    // Bends of a finished tree as drawn: a corner between terminals, or a
    // wire that ends on a terminal across its lead. A rail that runs
    // straight over the tip of a terminal does not bend there.
    fn bends(&self, tree: &Tree) -> usize {
        tree.iter()
            .filter(|&(&point, neighbors)| match self.leads.get(&point) {
                Some(leads) => {
                    let across = |next: &&Point| !leads.contains(&Axis::between(point, **next));
                    neighbors.iter().filter(across).count() == 1
                }
                None => neighbors.len() == 2 && straight_axis(point, neighbors).is_none(),
            })
            .count()
    }

    fn allows_node(&self, net: &str, point: Point, endpoint: bool) -> bool {
        if let Some(pins) = self.pins.get(&point)
            && (!endpoint || pins.iter().any(|(_, pin)| pin.net_id != Some(net)))
        {
            return false;
        }
        self.bends
            .get(&point)
            .is_none_or(|nets| nets.len() == 1 && nets.contains(net))
    }

    fn allows_edge(&self, a: Point, b: Point, axis: Axis) -> bool {
        for point in [a, b] {
            if let Some(wire) = self.wires.get(&point)
                && !wire.crossable.is_some_and(|other| other != axis)
            {
                return false;
            }
        }
        let wire = Rect::between(a, b);
        self.obstacles.iter().all(|obstacle| {
            let Some(contact) = wire.intersection(obstacle.bounds) else {
                return true;
            };
            self.allows_contact(wire, axis, obstacle, contact)
        })
    }

    fn allows_contact(&self, wire: Rect, axis: Axis, obstacle: &Obstacle, contact: Rect) -> bool {
        let Rect { min: a, max: b } = wire;
        obstacle.symbol.is_some_and(|(part, center)| {
            let owns_pin = |at| {
                self.pins
                    .get(&at)
                    .is_some_and(|pins| pins.iter().any(|(_, pin)| pin.part_id == part))
            };
            if contact.min == contact.max
                && (contact.min == a || contact.min == b)
                && owns_pin(contact.min)
            {
                return true;
            }
            // The terminal face contains only the tip of its lead. Meeting
            // it tangentially lets opposing tips share a straight rail.
            let normal = if axis == Axis::Horizontal { 1 } else { 0 };
            let mut tip = center;
            tip[normal] = a[normal];
            obstacle.terminal_face_is_clear
                && (a[normal] == obstacle.bounds.min[normal]
                    || a[normal] == obstacle.bounds.max[normal])
                && (owns_pin(tip)
                    || obstacle.split_input_face
                        && self.pins.iter().any(|(at, pins)| {
                            at[normal] == a[normal]
                                && pins.iter().any(|(_, pin)| pin.part_id == part)
                        }))
        })
    }

    fn jump_fits(&self, point: Point) -> bool {
        let envelope = jump_envelope(point);
        self.obstacles
            .iter()
            .all(|obstacle| envelope.intersection(obstacle.bounds).is_none())
    }

    fn branch(
        &self,
        net: &str,
        start: Point,
        lead: Option<Axis>,
        waypoints: &[Point],
        goals: &BTreeSet<Point>,
        tree: &Tree,
    ) -> Option<Vec<Point>> {
        if tree.contains_key(&start) {
            // Adding a path from a coincident terminal back into the tree
            // would create a cycle and make a wire's terminal sides ambiguous.
            return (goals.contains(&start)
                && waypoints.iter().all(|&point| point == start)
                && self.allows_node(net, start, true))
            .then_some(vec![start]);
        }
        let mut path = vec![start];
        let mut avoid: BTreeSet<_> = tree.keys().copied().collect();
        let mut incoming_axis = None;
        let mut lead = lead;
        for (i, &waypoint) in waypoints.iter().enumerate() {
            let previous = *path.last().unwrap();
            if waypoint == previous {
                continue;
            }
            let joins_tree = i + 1 == waypoints.len() && goals.contains(&waypoint);
            if path.contains(&waypoint) || (tree.contains_key(&waypoint) && !joins_tree) {
                return None;
            }
            let leg = self.path(
                net,
                previous,
                incoming_axis,
                lead.take(),
                &BTreeSet::from([waypoint]),
                &avoid,
            )?;
            incoming_axis = leg.last_chunk().map(|&[a, b]| Axis::between(a, b));
            avoid.extend(leg.iter().take(leg.len() - 1).copied());
            path.extend(leg.into_iter().skip(1));
        }
        let goals = goals
            .iter()
            .filter(|goal| !path[..path.len() - 1].contains(goal))
            .copied()
            .collect();
        let last = *path.last().unwrap();
        let leg = self.path(net, last, incoming_axis, lead, &goals, &avoid)?;
        path.extend(leg.into_iter().skip(1));
        Some(path)
    }
}

fn prepare_board<'a, 'b>(
    document: &'a Document,
    obstacles: &'b [Obstacle<'a>],
    pins: &'b BTreeMap<String, Pin<'a>>,
    symbols: &[super::Symbol],
    segments: &[Segment],
    issues: &mut Vec<Issue>,
    fixed: &BTreeMap<String, RouteTree>,
    extra_points: impl IntoIterator<Item = Point>,
) -> (Board<'a, 'b>, BTreeMap<&'b str, Axis>) {
    let mut grid_pins = GridPins::new();
    for (id, pin) in pins.iter() {
        grid_pins.entry(pin.at).or_default().push((id, pin));
    }
    for (&point, at) in &grid_pins {
        for (i, (a, first)) in at.iter().enumerate() {
            for (b, second) in &at[i + 1..] {
                if first.net_id.is_none() || first.net_id != second.net_id {
                    issues.push(Issue {
                        code: "overlap",
                        targets: [Target::new("pin", a), Target::new("pin", b)],
                        area: Rect::point(point),
                    });
                }
            }
        }
    }

    // A net label's terminal is on the flat end of its tag, not on a lead.
    let leads: BTreeMap<&str, Axis> = symbols
        .iter()
        .filter(|symbol| symbol.kind != PartKind::Label)
        .flat_map(|symbol| {
            pins.iter()
                .filter(move |(_, pin)| pin.part_id == symbol.id)
                .map(move |(id, pin)| {
                    let direction = lead_direction(symbol, pin.at);
                    (id.as_str(), Axis::between([0, 0], direction))
                })
        })
        .collect();
    let mut bends: BTreeMap<Point, BTreeSet<&str>> = BTreeMap::new();
    for (net, terminals) in document.layout_nets() {
        if fixed.contains_key(net) {
            continue;
        }
        for terminal in terminals.iter().filter(|_| terminals.len() > 1) {
            if let Some(bend) = document.layout_bend(terminal) {
                bends.entry(scene(bend)).or_default().insert(net);
            }
        }
    }
    let mut lead_points: BTreeMap<Point, Vec<Axis>> = BTreeMap::new();
    for (&id, &axis) in &leads {
        lead_points.entry(pins[id].at).or_default().push(axis);
    }
    let board = Board {
        grid: Grid::new(
            grid_pins
                .keys()
                .chain(bends.keys())
                .copied()
                .chain(segments.iter().flat_map(|s| [s.from, s.to]))
                .chain(extra_points),
            obstacles,
        ),
        obstacles,
        pins: grid_pins,
        bends,
        leads: lead_points,
        wires: BTreeMap::new(),
        crossing_cost: 0,
        extra_left: Cell::new(MAX_EXTRA),
        optional: false,
        #[cfg(test)]
        expanded: Cell::new(0),
    };

    (board, leads)
}

pub(super) fn route<'a>(
    document: &'a Document,
    obstacles: &[Obstacle<'a>],
    layout: &mut Layout<'a>,
    fixed: &BTreeMap<String, RouteTree>,
    grid: Option<Grid>,
) -> (usize, Grid) {
    let Layout {
        pins,
        symbols,
        segments,
        junctions,
        jumps,
        issues,
        signal_nets,
        ..
    } = layout;
    let (mut board, leads) = prepare_board(
        document, obstacles, pins, symbols, segments, issues, fixed, None,
    );
    if let Some(grid) = grid {
        board.grid = grid;
    }
    if !fixed.is_empty() {
        board.reserve_fixed(segments, jumps, issues);
    }
    let fixed_wires = board.wires.clone();
    let fixed_jumps = jumps.len();
    // A rail can close off a later net. Compare complete drawings, each on
    // a clean board so a narrower pass has exactly its original search space.
    let mut best: Option<((usize, usize, usize), Routes, Vec<Jump>)> = None;
    let mut retry = false;
    let mut next = Some(Rails::Power(signal_nets));
    while let Some(rails) = next {
        board.wires = fixed_wires.clone();
        board.extra_left.set(MAX_EXTRA);
        let mut drawn = jumps[..fixed_jumps].to_vec();
        let (routes, narrower) =
            first_pass(&mut board, document, pins, &leads, &mut drawn, fixed, rails);
        let failures: usize = routes.values().map(|(_, r)| r.failures.len()).sum();
        let turns: usize = routes.values().map(|(_, r)| r.turns).sum();
        let score = (failures, drawn.len(), turns);
        let kept = best.as_ref().is_none_or(|(old, ..)| score <= *old);
        if kept {
            best = Some((score, routes, drawn));
        }
        // Crossings are retried only on the board as the last pass left it.
        retry = kept && !matches!(rails, Rails::Off);
        next = narrower;
    }
    let (_, mut routes, drawn) = best.unwrap();
    *jumps = drawn;
    if retry {
        // Freeze the original candidates. A wire freed by an earlier retry
        // may already have lost all its crossings by the time we reach it.
        let candidates: BTreeSet<_> = jumps
            .iter()
            .flat_map(|jump| [jump.horizontal_net_id, jump.vertical_net_id])
            .map(|net| (!signal_nets.contains(net), net))
            .collect();

        board.optional = true;
        board.crossing_cost = CROSSING_COST;
        for (power, net) in candidates {
            if board.extra_left.get() == 0 {
                break;
            }
            let Some((ids, route)) = routes.get_mut(net) else {
                continue; // Fixed nets are never rerouted.
            };
            if !route.automatic() || (power && (ids.len() == 2 || route.turns == 0)) {
                continue;
            }
            let count = board.remove(net, route, jumps);
            if count == 0 {
                continue;
            }
            let candidate = grow(&board, document, pins, &leads, net, ids);
            let saved = count.saturating_sub(candidate.crossings);
            let extra = CROSSING_COST * saved;
            if candidate.failures.is_empty()
                && saved > 0
                && candidate.turns <= route.turns + extra
                && candidate.length <= route.length + BEND_LENGTH * extra as i64
            {
                *route = candidate;
            }
            board.place(net, route, jumps);
        }
    }
    #[cfg(test)]
    EXPANDED.set(board.expanded.get());
    let mut bend_count = 0;
    for (net, (ids, route)) in routes {
        if route.attached.len() < ids.len() {
            let attached: BTreeSet<_> = route.attached.values().flatten().copied().collect();
            layout.unattached.extend(
                ids.into_iter()
                    .map(String::as_str)
                    .filter(|id| !attached.contains(id)),
            );
        }
        bend_count += route.turns;
        for (&point, neighbors) in &route.tree {
            if neighbors.len() + route.attached.get(&point).map_or(0, Vec::len) >= 3 {
                junctions.push(Junction {
                    at: point,
                    net_id: net,
                });
            }
        }
        collect_segments(
            &route.tree,
            &route.attached,
            &route.waypoints,
            pins[route.root_id].at,
            route.root_id,
            net,
            segments,
        );
        issues.extend(route.failures);
    }
    (bend_count, board.grid)
}

type Routes<'a> = BTreeMap<&'a str, (Vec<&'a String>, Routed<'a>)>;

// How far a first pass may leave the sheet order.
#[derive(Clone, Copy)]
enum Rails<'a> {
    Off,
    // Tees and the rail orders every net compares.
    Shared,
    // Also the rail order only a three-terminal power net compares, given
    // the signal nets.
    Power(&'a BTreeSet<&'a str>),
}

#[cfg(test)]
thread_local! {
    // Rail orders grown for comparison on this thread.
    pub(super) static RAIL_CANDIDATES: Cell<usize> = const { Cell::new(0) };
    // Search states expanded by the last sheet routed on this thread.
    pub(super) static EXPANDED: Cell<usize> = const { Cell::new(0) };
}

// Also returns the pass to compare with when a net failed after a choice
// that pass would not have made.
fn first_pass<'a, 'r>(
    board: &mut Board<'a, '_>,
    document: &'a Document,
    pins: &BTreeMap<String, Pin>,
    leads: &BTreeMap<&str, Axis>,
    jumps: &mut Vec<Jump<'a>>,
    fixed: &BTreeMap<String, RouteTree>,
    rails: Rails<'r>,
) -> (Routes<'a>, Option<Rails<'r>>) {
    let mut routes = BTreeMap::new();
    // The widest pass that would not have made a choice made so far, and
    // what it was when a net last failed.
    let mut without = None;
    let mut narrower = None;
    for (net, ids) in document.layout_nets() {
        if ids.len() < 2 || fixed.contains_key(net) {
            continue;
        }
        // Grow the tree in sheet order, attaching unbent terminals first.
        let mut ids: Vec<_> = ids.iter().collect();
        ids.sort_unstable_by_key(|&id| {
            let [x, y] = pins[id].at;
            (document.layout_bend(id).is_some(), y, x, id)
        });

        let mut route = grow(board, document, pins, leads, net, &ids);
        if !route.failures.is_empty() {
            narrower = without;
        }
        let allowed = !matches!(rails, Rails::Off);
        if allowed
            && route.automatic()
            && route.turns > 0
            && let &[a, b, c] = ids.as_slice()
            && let Some(tee) =
                junction::automatic_tee(board, net, [a, b, c].map(|id| pins[id].at), &route)
        {
            without = without.or(Some(Rails::Off));
            route = tee;
        }
        // Compare the rail and sheet orders before occupying any channel.
        if allowed && board.extra_left.get() > 0 && route.automatic() && route.turns > 0 {
            let power = ids.len() == 3
                && matches!(rails, Rails::Power(signals) if !signals.contains(net.as_str()));
            let rail = rail_order(&ids, pins, leads, power);
            if rail != ids {
                if power {
                    without = Some(Rails::Shared);
                }
                #[cfg(test)]
                RAIL_CANDIDATES.with(|count| count.set(count.get() + 1));
                board.optional = true;
                let aligned = grow(board, document, pins, leads, net, &rail);
                board.optional = false;
                // A power wire that ends on a terminal across its lead
                // looks bent there, so a rail one row away may replace it.
                let bends = |route: &Routed| {
                    if power {
                        board.bends(&route.tree)
                    } else {
                        route.turns
                    }
                };
                let (before, after) = (bends(&route), bends(&aligned));
                let adopted = aligned.failures.is_empty()
                    && (after, aligned.length) < (before, route.length)
                    && aligned.length <= route.length + BEND_LENGTH * (before - after) as i64
                    && aligned.crossings <= route.crossings;
                if adopted {
                    without = without.or(Some(Rails::Off));
                    route = aligned;
                }
                // The order every net compares is kept for the single
                // retry even if it loses here. One that only a power net
                // compares has to win first.
                if adopted || !power {
                    ids = rail;
                }
            }
        }
        board.place(net, &route, jumps);
        routes.insert(net.as_str(), (ids, route));
    }

    (routes, narrower)
}

const MAX_EXPANDED: usize = 4096;
const MAX_EXTRA: usize = 1024;

// One crossing can pay for two bends. Limit added wire separately so
// that saving a single bend never justifies an arbitrarily long detour.
const CROSSING_COST: usize = 2;
const BEND_LENGTH: i64 = 6 * GRID_PITCH;

fn rail_order<'a>(
    ids: &[&'a String],
    pins: &BTreeMap<String, Pin>,
    leads: &BTreeMap<&str, Axis>,
    power: bool,
) -> Vec<&'a String> {
    let mut rail = ids.to_vec();
    let anchor = ids
        .iter()
        .find(|id| leads.get(id.as_str()) == Some(&Axis::Horizontal));
    // Only consider a rail when four terminals or more share a row or
    // column. A three-terminal power net compares too, and a port or
    // series part gives its rail a row even when the parts hanging from
    // it are not aligned.
    if ids.len() < 4 && !power
        || !(power && anchor.is_some())
            && ids
                .windows(2)
                .all(|pair| pins[pair[0]].at[1] != pins[pair[1]].at[1])
            && ids
                .iter()
                .map(|id| pins[*id].at[0])
                .collect::<BTreeSet<_>>()
                .len()
                == ids.len()
    {
        return rail;
    }
    let left = ids.iter().map(|id| pins[*id].at[0]).min().unwrap();
    let right = ids.iter().map(|id| pins[*id].at[0]).max().unwrap();
    let height = pins[*ids.last().unwrap()].at[1] - pins[ids[0]].at[1];
    // Stable sorts retain the original sheet order on ties.
    if let Some(anchor) = anchor {
        // Extend the lead along its row before attaching the farthest branch.
        let [x, y] = pins[*anchor].at;
        rail.sort_by_key(|id| {
            let [u, v] = pins[*id].at;
            let span = (u - x).abs();
            (v != y, if v == y { span } else { -span })
        });
    } else if height > right - left {
        rail.sort_by_key(|id| pins[*id].at[0] != left);
    } else {
        // Span the outside columns first. A lone pin parallel to a row
        // of terminals (often ground) gives the rail its own row.
        let mut rows = BTreeMap::new();
        for id in ids {
            *rows.entry(pins[*id].at[1]).or_insert(0) += 1;
        }
        rail.sort_by_key(|id| {
            let [x, y] = pins[*id].at;
            (rows.len() != 2 || rows[&y] != 1, x != left && x != right, x)
        });
    }
    rail
}

struct Routed<'a> {
    tree: Tree,
    root_id: &'a str,
    attached: BTreeMap<Point, Vec<&'a str>>,
    waypoints: BTreeSet<Point>,
    failures: Vec<Issue>,
    turns: usize,
    length: i64,
    crossings: usize,
}

impl Routed<'_> {
    fn automatic(&self) -> bool {
        self.waypoints.is_empty() && self.failures.is_empty()
    }
}

fn grow<'a>(
    board: &Board,
    document: &Document,
    pins: &BTreeMap<String, Pin>,
    leads: &BTreeMap<&str, Axis>,
    net: &str,
    ids: &[&'a String],
) -> Routed<'a> {
    let mut failures = Vec::new();
    let mut length = 0;
    let root_id = ids[0];
    let root = pins[root_id].at;
    let root_bend = document.layout_bend(root_id).map(scene);
    let mut tree = Tree::from([(root, Vec::new())]);
    let mut attached = BTreeMap::from([(root, vec![root_id.as_str()])]);
    let mut waypoints = BTreeSet::new();
    let mut connected = false;
    for id in ids.iter().copied().skip(1) {
        let start = pins[id].at;
        let goals: BTreeSet<_> = tree
            .keys()
            .filter(|point| !board.wires.contains_key(*point))
            .copied()
            .collect();
        let required: Vec<_> = document
            .layout_bend(id)
            .map(scene)
            .into_iter()
            .chain(root_bend.filter(|_| !connected))
            .collect();
        let lead = leads.get(id.as_str()).copied();
        if let Some(path) = board.branch(net, start, lead, &required, &goals, &tree) {
            for edge in path.windows(2) {
                let (a, b) = (edge[0], edge[1]);
                length += distance(a, b);
                tree.entry(a).or_default().push(b);
                tree.entry(b).or_default().push(a);
            }
            attached.entry(start).or_default().push(id);
            waypoints.extend(required);
            connected = true;
        } else {
            let area = required
                .iter()
                .fold(Rect::between(start, root), |area, &point| {
                    area.union(Rect::point(point))
                });
            failures.push(Issue {
                code: "routeFailed",
                targets: [Target::new("pin", id), Target::new("pin", root_id)],
                area,
            });
        }
    }

    Routed {
        turns: tree
            .iter()
            .filter(|(p, n)| n.len() == 2 && straight_axis(**p, n).is_none())
            .count(),
        crossings: tree.keys().filter(|p| board.wires.contains_key(*p)).count(),
        length,
        tree,
        root_id,
        attached,
        waypoints,
        failures,
    }
}

impl<'a> Board<'a, '_> {
    // Restore the other straight run at each jump. It may now be crossed again.
    fn remove(&mut self, net: &str, route: &Routed, jumps: &mut Vec<Jump<'a>>) -> usize {
        let crosses = |jump: &Jump| jump.horizontal_net_id == net || jump.vertical_net_id == net;
        let before = jumps.len();
        if !jumps.iter().any(crosses) {
            return 0;
        }
        for point in route.tree.keys() {
            self.wires.remove(point);
        }
        jumps.retain(|jump| {
            if !crosses(jump) {
                return true;
            }
            let (net, axis) = if jump.horizontal_net_id == net {
                (jump.vertical_net_id, Axis::Vertical)
            } else {
                (jump.horizontal_net_id, Axis::Horizontal)
            };
            self.wires.insert(
                jump.at,
                Occupied {
                    net,
                    crossable: Some(axis),
                },
            );
            false
        });
        before - jumps.len()
    }

    fn place(&mut self, net: &'a str, route: &Routed, jumps: &mut Vec<Jump<'a>>) {
        for (&point, neighbors) in &route.tree {
            let straight = straight_axis(point, neighbors);
            if let Some(other) = self.wires.get(&point) {
                if let (Some(axis), Some(other_axis)) = (straight, other.crossable) {
                    debug_assert_ne!(axis, other_axis);
                    let (horizontal, vertical) = if axis == Axis::Horizontal {
                        (net, other.net)
                    } else {
                        (other.net, net)
                    };
                    jumps.push(Jump {
                        at: point,
                        radius: JUMP_RADIUS,
                        horizontal_net_id: horizontal,
                        vertical_net_id: vertical,
                    });
                    // A third net may not visit this point.
                    self.wires.insert(
                        point,
                        Occupied {
                            net,
                            crossable: None,
                        },
                    );
                }
            } else if !neighbors.is_empty() {
                let crossable = straight.filter(|_| {
                    !route.attached.contains_key(&point)
                        && !self.bends.contains_key(&point)
                        && self.jump_fits(point)
                });
                self.wires.insert(point, Occupied { net, crossable });
            }
        }
    }
}

fn straight_axis(point: Point, neighbors: &[Point]) -> Option<Axis> {
    if let &[a, b] = neighbors {
        let axis = Axis::between(point, a);
        return (axis == Axis::between(point, b)).then_some(axis);
    }
    None
}

fn collect_segments<'a>(
    tree: &Tree,
    pins: &BTreeMap<Point, Vec<&'a str>>,
    waypoints: &BTreeSet<Point>,
    root: Point,
    root_id: &'a str,
    net: &'a str,
    segments: &mut Vec<Segment<'a>>,
) {
    // The lexicographically first terminal in each subtree represents its side
    // of the cut. The root terminal represents the other side.
    let mut order = Vec::new();
    let mut todo = vec![(root, root)];
    while let Some((point, parent)) = todo.pop() {
        order.push((point, parent));
        todo.extend(
            tree[&point]
                .iter()
                .filter(|&&next| next != parent)
                .map(|&next| (next, point)),
        );
    }
    let mut representative: BTreeMap<_, _> = pins
        .iter()
        .map(|(&at, ids)| (at, *ids.iter().min().unwrap()))
        .collect();
    for &(point, parent) in order.iter().rev().take(order.len() - 1) {
        let terminal = representative[&point];
        let previous = representative.entry(parent).or_insert(terminal);
        *previous = (*previous).min(terminal);
    }

    for &(point, parent) in order.iter().skip(1) {
        let keep = |at| {
            pins.contains_key(&at)
                || waypoints.contains(&at)
                || straight_axis(at, &tree[&at]).is_none()
        };
        if keep(point) {
            let (mut at, mut child) = (parent, point);
            while !keep(at) {
                let next = *tree[&at].iter().find(|&&next| next != child).unwrap();
                (at, child) = (next, at);
            }
            segments.push(Segment {
                from: at,
                to: point,
                net_id: net,
                terminals: [root_id, representative[&point]],
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board<'a>(points: impl Iterator<Item = Point>) -> Board<'a, 'a> {
        Board {
            grid: Grid::new(points, &[]),
            obstacles: &[],
            pins: BTreeMap::new(),
            bends: BTreeMap::new(),
            leads: BTreeMap::new(),
            wires: BTreeMap::new(),
            crossing_cost: 0,
            extra_left: Cell::new(MAX_EXTRA),
            optional: false,
            expanded: Cell::new(0),
        }
    }

    #[test]
    fn optional_paths_share_one_allowance_without_limiting_required_paths() {
        let mut board = board([[0, 0], [64, 0]].into_iter());
        let path = |board: &Board| {
            board.path(
                "net",
                [0, 0],
                None,
                None,
                &BTreeSet::from([[64, 0]]),
                &BTreeSet::new(),
            )
        };
        board.extra_left.set(3);
        board.optional = true;
        assert!(path(&board).is_some());
        assert!(path(&board).is_none());
        assert_eq!(board.expanded.get(), 3);
        board.optional = false;
        assert!(path(&board).is_some());
    }

    #[test]
    fn route_cost_prefers_fewer_turns_then_shorter_length() {
        let start = [0, 0];
        let goals = BTreeSet::from([[32, 32], [128, 0], [160, 0]]);
        let board = board(goals.iter().copied().chain([start]));
        let path = board
            .path("net", start, None, None, &goals, &BTreeSet::new())
            .unwrap();
        assert_eq!(path.last(), Some(&[128, 0]));
        assert!(path.iter().all(|point| point[1] == 0));
    }

    #[test]
    fn a_goal_no_wire_may_end_on_fails_without_searching() {
        // Another net owns the only goal, as when two terminals of
        // different nets are dropped on one grid point.
        let goal = [320, 320];
        let mut board = board((0..=10).map(|i| [32 * i, 32 * i]));
        board.bends.insert(goal, BTreeSet::from(["other"]));
        let path = board.path(
            "net",
            [0, 0],
            None,
            None,
            &BTreeSet::from([goal]),
            &BTreeSet::new(),
        );
        assert_eq!(path, None);
        assert_eq!(board.expanded.get(), 0);
    }

    #[test]
    fn lead_costs_do_not_widen_an_unobstructed_search() {
        // Both terminals have vertical leads and share a row: the straight
        // wire crosses both leads, which the lower bound must already count.
        let (start, goal) = ([0, 160], [320, 160]);
        let mut board = board((0..=10).map(|i| [32 * i, 32 * i]));
        board.leads.insert(goal, vec![Axis::Vertical]);
        let path = board
            .path(
                "net",
                start,
                None,
                Some(Axis::Vertical),
                &BTreeSet::from([goal]),
                &BTreeSet::new(),
            )
            .unwrap();
        assert_eq!(path.len(), 11);
        assert!(path.iter().all(|point| point[1] == 160));
        assert_eq!(board.expanded.get(), 10);
    }
}
