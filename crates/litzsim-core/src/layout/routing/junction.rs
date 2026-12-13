//! A requested T has three separate legs. Reuse the normal path search,
//! constraining just its first step and reserving previous legs.
use super::{Board, Cost, Document, GRID_PITCH, Point, RouteTree, prepare_board, scene};
use crate::circuit::Error;
use std::collections::{BTreeMap, BTreeSet};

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
