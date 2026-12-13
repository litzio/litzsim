//! Automatic tees use straight runs only. A requested T can also search
//! for detours, constraining its first step and reserving previous legs.
use super::{
    Axis, Board, Cost, Document, GRID_PITCH, Point, RouteTree, Routed, Tree, distance,
    prepare_board, scene,
};
use crate::circuit::Error;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn automatic_tee<'a>(
    board: &Board,
    net: &str,
    pins: [Point; 3],
    route: &Routed<'a>,
) -> Option<Routed<'a>> {
    // The stem must project strictly inside the aligned pair. There can
    // be only one such pair, even when the leg is off centre.
    let [a, b, stem] = pins;
    let [a, b, stem] = [[a, b, stem], [b, stem, a], [stem, a, b]]
        .into_iter()
        .find(|&[a, b, stem]| {
            let bounds = super::Rect::between(a, b);
            let k = Axis::between(a, b) as usize;
            a[1 - k] == b[1 - k]
                && stem[1 - k] != a[1 - k]
                && bounds.min[k] < stem[k]
                && stem[k] < bounds.max[k]
        })?;
    let axis = Axis::between(a, b);
    let k = axis as usize;
    let j = 1 - k;
    let mut at = stem;
    at[j] = a[j];
    let span = stem[j] - a[j];
    let stem_axis = Axis::between(stem, at);
    let offsets = match (board.across_lead(a, axis), board.across_lead(b, axis)) {
        // Half bridge: connect the aligned pins directly.
        (false, false) => vec![0],
        // Parallel inputs: try one pitch before the pair, then halfway
        // back if an obstacle blocks the shorter path.
        (true, true)
            if a[k] + b[k] == 2 * stem[k]
                && span.abs() >= 2 * GRID_PITCH
                && !board.across_lead(stem, stem_axis) =>
        {
            let mut offsets = vec![
                span.signum() * GRID_PITCH,
                span / (2 * GRID_PITCH) * GRID_PITCH,
            ];
            offsets.dedup();
            offsets
        }
        _ => return None,
    };
    // The normal search charges a bend for leaving a lead sideways.
    let straightens_lead = !board.across_lead(stem, stem_axis)
        && board.across_lead(stem, Axis::between(stem, route.tree[&stem][0]));
    for offset in offsets {
        at[j] = a[j] + offset;
        let turns = if offset == 0 { 0 } else { 2 };
        let length = distance(a, b) + span.abs() + offset.abs();
        let saved = route.turns.checked_sub(turns)? + usize::from(straightens_lead);
        if length > route.length + super::BEND_LENGTH * saved as i64 {
            continue;
        }
        let Some(tree) = tee_tree(board, net, pins, at, j) else {
            continue;
        };
        let crossings = tree.keys().filter(|p| board.wires.contains_key(*p)).count();
        if crossings <= route.crossings
            && (saved > 0 || length < route.length || crossings < route.crossings)
        {
            return Some(Routed {
                tree,
                turns,
                length,
                crossings,
                attached: route.attached.clone(),
                root_id: route.root_id,
                waypoints: BTreeSet::new(),
                failures: vec![],
            });
        }
    }
    None
}

fn tee_tree(board: &Board, net: &str, pins: [Point; 3], at: Point, j: usize) -> Option<Tree> {
    // Use the same sparse samples as searched paths. In particular, an
    // off-grid midpoint cannot be reserved for subsequent nets.
    let mut tree = Tree::new();
    for mut p in pins {
        let mut corner = p;
        corner[j] = at[j];
        for goal in [corner, at] {
            if board.wires.contains_key(&goal) {
                return None;
            }
            let axis = Axis::between(p, goal);
            let k = axis as usize;
            let lines = if k == 0 { &board.grid.x } else { &board.grid.y };
            let mut i = lines.binary_search(&p[k]).ok()?;
            let end = lines.binary_search(&goal[k]).ok()?;
            while i != end {
                i = if i < end { i + 1 } else { i - 1 };
                let mut q = p;
                q[k] = lines[i];
                if !board.allows_node(net, q, false) || !board.allows_edge(p, q, axis) {
                    return None;
                }
                tree.entry(p).or_default().push(q);
                tree.entry(q).or_default().push(p);
                p = q;
            }
        }
    }
    Some(tree)
}

fn triples(n: usize) -> impl Iterator<Item = [usize; 3]> {
    (0..n).flat_map(move |i| {
        (0..n).flat_map(move |j| {
            (0..n)
                .filter(move |&k| i != j && j != k && i != k)
                .map(move |k| [i, j, k])
        })
    })
}

pub(crate) fn junction_routes(
    document: &Document,
    net: &str,
    grid: [i32; 2],
) -> Result<Vec<RouteTree>, Error> {
    let pins = &document.layout_nets()[net];
    let invalid = |why: &str| Error::invalid(net, format!("junctionGrid {grid:?}: {why}"));
    if pins.len() != 3 {
        return Err(invalid("expected exactly three terminals"));
    }
    let at = scene(grid.map(i64::from));
    let fixed = &document.circuit().routes;
    let (mut layout, mut obstacles, _) = super::super::prepare(document, fixed)?;
    // Captions are placed again around the chosen tree. Symbol bounds
    // include the immovable network tags.
    obstacles.retain(|obstacle| obstacle.symbol.is_some());
    let (mut board, _) = prepare_board(
        document,
        &obstacles,
        &layout.pins,
        &layout.symbols,
        &layout.segments,
        &mut layout.issues,
        fixed,
        Some(at),
    );
    board.reserve_fixed(&layout.segments, &mut layout.jumps, &mut layout.issues);
    board.crossing_cost = super::CROSSING_COST;
    let mut ids: Vec<_> = pins.iter().collect();
    ids.sort();
    let positions = ids
        .iter()
        .map(|id| layout.pins[*id].at)
        .collect::<BTreeSet<_>>();
    if positions.len() != 3 || board.pins.contains_key(&at) {
        return Err(invalid(
            "the junction and terminals need distinct positions",
        ));
    }
    let mut candidates = Vec::new();
    // Grid::neighbors visits right, down, left, up. Grid::new adds one
    // adjacent line on either side of the requested junction.
    let steps: Vec<_> = board.grid.neighbors(at).collect();
    for order in triples(3) {
        let targets = order.map(|i| (ids[i], layout.pins[ids[i]].at));
        for directions in triples(4) {
            if let Some(candidate) = legs(&board, net, at, targets, directions.map(|i| steps[i])) {
                candidates.push(candidate);
            }
        }
    }
    candidates.sort_by(|(a, left), (b, right)| {
        (a, &left.points, &left.edges).cmp(&(b, &right.points, &right.edges))
    });
    candidates.dedup();
    if candidates.is_empty() {
        return Err(invalid("cannot route three disjoint legs"));
    }
    Ok(candidates.into_iter().map(|(_, tree)| tree).collect())
}

fn legs(
    board: &Board,
    net: &str,
    at: Point,
    targets: [(&String, Point); 3],
    steps: [Point; 3],
) -> Option<(Cost, RouteTree)> {
    let mut avoid = BTreeSet::new();
    let grid = |p: Point| p.map(|v| v / GRID_PITCH);
    let mut tree = RouteTree {
        points: vec![grid(at)],
        edges: vec![],
        pins: BTreeMap::new(),
    };
    let mut cost = (0, 0, 0);
    for ((id, goal), first) in targets.into_iter().zip(steps) {
        let (leg, path) = board.search(
            net,
            (at, Some(first)),
            None,
            None,
            &BTreeSet::from([goal]),
            &avoid,
        )?;
        cost = (cost.0 + leg.0, cost.1 + leg.1, cost.2 + leg.2);
        avoid.extend(path.iter().skip(1).copied());
        let mut previous = 0;
        for i in 1..path.len() {
            if i + 1 < path.len() && (0..2).any(|k| path[i - 1][k] == path[i + 1][k]) {
                continue;
            }
            let next = tree.points.len();
            tree.points.push(grid(path[i]));
            tree.edges.push([previous, next]);
            previous = next;
        }
        tree.pins.insert(id.clone(), previous);
    }
    let positions = targets.map(|(id, p)| (id.clone(), grid(p))).into();
    let ids = targets.map(|(id, _)| id.clone());
    Some((cost, tree.normalized(net, &ids, &positions).ok()?))
}
