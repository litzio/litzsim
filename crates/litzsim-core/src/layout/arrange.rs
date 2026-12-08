//! Experimental placement for signal-only blocks.

use super::{GRID_PITCH, symbols};
use crate::circuit::{Document, Error, PinKind};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Instant;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Arrangement {
    document: Value,
    elapsed_micros: u128,
    moved_count: usize,
    feedback_edge_count: usize,
}

#[derive(Clone, Copy)]
struct Edge {
    from: usize,
    to: usize,
    from_y: i64,
    to_y: i64,
}

#[derive(Clone, Copy)]
struct Vertex {
    old_y: i64,
    top: i64,
    bottom: i64,
}

pub fn arrange_controls(bytes: &[u8]) -> Result<Arrangement, Error> {
    let document = Document::from_bytes(bytes)?;
    // Carry through the source fields verbatim in JSON, including optional
    // electrical parameters that the normal circuit writer canonicalizes.
    let mut source: Value = serde_json::from_slice(bytes)
        .map_err(|error| Error::new("invalidCircuit", error.to_string()))?;
    let start = Instant::now();
    let circuit = document.circuit();
    let connections = circuit.connections();
    let mut ids = Vec::new();
    let mut vertices = Vec::new();
    let mut ports = BTreeMap::new();
    let mut left = i64::MAX;
    let mut top = i64::MAX;
    let mut fixed_bottom = None::<i64>;
    let mut half_width = 1;

    for part in document.layout_parts() {
        let placement = part.placement;
        left = left.min(i64::from(placement.x));
        top = top.min(i64::from(placement.y));
        let pins = circuit.parts[part.id].pins();
        if pins.is_empty() || !pins.iter().all(|(_, _, kind)| kind.is_signal()) {
            let (symbol, captions) = symbols::geometry(part, None, |_| true);
            let bottom = captions
                .iter()
                .map(|caption| caption.bounds.max[1])
                .fold(symbol.bounds.max[1], i64::max);
            let bottom = -(-bottom).div_euclid(GRID_PITCH);
            fixed_bottom = Some(fixed_bottom.map_or(bottom, |old| old.max(bottom)));
            continue;
        }

        let index = ids.len();
        ids.push((part.id, placement));
        let mut vertex = Vertex {
            old_y: i64::from(placement.y),
            top: 1,
            bottom: 1,
        };
        for (pin, [x, y], kind) in pins {
            let y = i64::from(y);
            half_width = half_width.max(i64::from(x).abs());
            vertex.top = vertex.top.max(-y);
            vertex.bottom = vertex.bottom.max(y);
            ports.insert(format!("{}.{pin}", part.id), (index, y, kind));
        }
        vertices.push(vertex);
    }

    let mut edges = Vec::new();
    for net in connections.nets.values().filter(|net| net.signal) {
        let terminals: Vec<_> = net
            .terminals
            .iter()
            .filter_map(|terminal| ports.get(*terminal).copied())
            .collect();
        for &(from, from_y, _) in terminals
            .iter()
            .filter(|terminal| terminal.2 == PinKind::SignalOutput)
        {
            for &(to, to_y, _) in terminals
                .iter()
                .filter(|terminal| terminal.2 == PinKind::SignalInput)
            {
                edges.push(Edge {
                    from,
                    to,
                    from_y,
                    to_y,
                });
            }
        }
    }

    let (groups, ranks, forward, feedback_edge_count) = layering(vertices.len(), &edges);
    let pitch = (2 * half_width + 2).max(5);
    let mut row = fixed_bottom.map_or(top, |bottom| bottom + 3);
    let mut moved = BTreeSet::new();
    for group in groups {
        let (positions, height) = coordinates(&vertices, &group, &ranks, &forward);
        for (index, y) in positions {
            let (id, old) = ids[index];
            let x = left + ranks[index] as i64 * pitch;
            let y = row + y;
            let (x, y) = match (i32::try_from(x), i32::try_from(y)) {
                (Ok(x), Ok(y)) => (x, y),
                _ => {
                    return Err(Error::invalid(
                        id,
                        "Arranged position is outside the grid range",
                    ));
                }
            };
            if [x, y] != [old.x, old.y] || old.rotation.unwrap_or(0) != 0 || old.mirror.is_some() {
                source["layout"][id] = json!({ "x": x, "y": y });
                moved.insert(id);
            }
        }
        row += height + 3;
    }
    if let Some(bends) = source.get_mut("bends").and_then(Value::as_object_mut) {
        bends.retain(|terminal, _| {
            !terminal
                .split_once('.')
                .is_some_and(|(id, _)| moved.contains(id))
        });
    }
    Ok(Arrangement {
        document: source,
        elapsed_micros: start.elapsed().as_micros(),
        moved_count: moved.len(),
        feedback_edge_count,
    })
}

fn layering(count: usize, edges: &[Edge]) -> (Vec<Vec<usize>>, Vec<usize>, Vec<Edge>, usize) {
    let mut outgoing = vec![Vec::new(); count];
    let mut neighbors = vec![Vec::new(); count];
    let mut incoming = vec![0; count];
    for (index, edge) in edges.iter().enumerate() {
        outgoing[edge.from].push(index);
        neighbors[edge.from].push(edge.to);
        neighbors[edge.to].push(edge.from);
        incoming[edge.to] += 1;
    }

    // Discover weak components and omit DFS back edges when assigning ranks.
    // Favor original sources as roots, then fall back to stable part order.
    let mut groups = Vec::new();
    let mut assigned = vec![false; count];
    let mut state = vec![0; count];
    let mut feedback = vec![false; edges.len()];
    for root in 0..count {
        if assigned[root] {
            continue;
        }
        let mut group = vec![root];
        assigned[root] = true;
        let mut cursor = 0;
        while cursor < group.len() {
            for &other in &neighbors[group[cursor]] {
                if !assigned[other] {
                    assigned[other] = true;
                    group.push(other);
                }
            }
            cursor += 1;
        }
        group.sort_unstable_by_key(|&node| (incoming[node] != 0, node));
        for &start in &group {
            if state[start] != 0 {
                continue;
            }
            state[start] = 1;
            let mut stack = vec![(start, outgoing[start].iter())];
            while let Some((node, next_edge)) = stack.last_mut() {
                if let Some(&index) = next_edge.next() {
                    let to = edges[index].to;
                    match state[to] {
                        0 => {
                            state[to] = 1;
                            stack.push((to, outgoing[to].iter()));
                        }
                        1 => feedback[index] = true,
                        _ => {}
                    }
                } else {
                    state[*node] = 2;
                    stack.pop();
                }
            }
        }
        groups.push(group);
    }

    let mut removed = 0;
    let mut forward = Vec::new();
    for (&removed_edge, &edge) in feedback.iter().zip(edges) {
        if removed_edge {
            incoming[edge.to] -= 1;
            removed += 1;
        } else {
            forward.push(edge);
        }
    }
    let mut ready: VecDeque<_> = (0..count).filter(|&node| incoming[node] == 0).collect();
    let mut ranks = vec![0; count];
    while let Some(node) = ready.pop_front() {
        for &index in outgoing[node].iter().filter(|&&index| !feedback[index]) {
            let to = edges[index].to;
            ranks[to] = ranks[to].max(ranks[node] + 1);
            incoming[to] -= 1;
            if incoming[to] == 0 {
                ready.push_back(to);
            }
        }
    }
    (groups, ranks, forward, removed)
}

fn coordinates(
    real: &[Vertex],
    group: &[usize],
    ranks: &[usize],
    edges: &[Edge],
) -> (Vec<(usize, i64)>, i64) {
    let mut local = vec![None; real.len()];
    let mut vertices = Vec::new();
    let mut layers = vec![Vec::new(); 1 + group.iter().map(|&node| ranks[node]).max().unwrap()];
    for &node in group {
        local[node] = Some(vertices.len());
        layers[ranks[node]].push(vertices.len());
        vertices.push(real[node]);
    }

    // Virtual vertices let every link contribute to the adjacent-layer sweeps,
    // including branches that span several ranks.
    let mut links = Vec::new();
    for edge in edges {
        let (Some(mut from), Some(to)) = (local[edge.from], local[edge.to]) else {
            continue;
        };
        let first = ranks[edge.from];
        let last = ranks[edge.to];
        let mut from_y = edge.from_y;
        for (rank, layer) in layers.iter_mut().enumerate().take(last).skip(first + 1) {
            let virtual_node = vertices.len();
            let ratio = (rank - first) as f64 / (last - first) as f64;
            let old_y =
                real[edge.from].old_y as f64 * (1.0 - ratio) + real[edge.to].old_y as f64 * ratio;
            vertices.push(Vertex {
                old_y: old_y.round() as i64,
                top: 0,
                bottom: 0,
            });
            layer.push(virtual_node);
            links.push(Edge {
                from,
                to: virtual_node,
                from_y,
                to_y: 0,
            });
            from = virtual_node;
            from_y = 0;
        }
        links.push(Edge {
            from,
            to,
            from_y,
            to_y: edge.to_y,
        });
    }

    let mut predecessors = vec![Vec::new(); vertices.len()];
    let mut successors = vec![Vec::new(); vertices.len()];
    for edge in links {
        predecessors[edge.to].push((edge.from, edge.from_y, edge.to_y));
        successors[edge.from].push((edge.to, edge.to_y, edge.from_y));
    }
    let mut order = vec![0; vertices.len()];
    for layer in &mut layers {
        layer.sort_by_key(|&node| vertices[node].old_y);
        for (position, &node) in layer.iter().enumerate() {
            order[node] = position as i64;
        }
    }
    for _ in 0..2 {
        for layer in layers.iter_mut().skip(1) {
            sweep(layer, &predecessors, &mut order);
        }
        for layer in layers.iter_mut().rev().skip(1) {
            sweep(layer, &successors, &mut order);
        }
    }

    let mut y = vec![0; vertices.len()];
    for layer in layers {
        let mut floor = 0;
        for node in layer {
            let vertex = vertices[node];
            let aligned = average(&predecessors[node], |(other, off, own)| {
                y[other] + off - own
            });
            y[node] = aligned
                .map_or(floor + vertex.top, |desired| desired.round() as i64)
                .max(floor + vertex.top);
            floor = y[node] + vertex.bottom + 2;
        }
    }
    let height = group
        .iter()
        .enumerate()
        .map(|(i, _)| y[i] + vertices[i].bottom)
        .max()
        .unwrap();
    (group.iter().copied().zip(y).collect(), height)
}

fn average(
    links: &[(usize, i64, i64)],
    position: impl Fn((usize, i64, i64)) -> i64,
) -> Option<f64> {
    (!links.is_empty())
        .then(|| links.iter().copied().map(position).sum::<i64>() as f64 / links.len() as f64)
}

fn sweep(layer: &mut [usize], neighbors: &[Vec<(usize, i64, i64)>], order: &mut [i64]) {
    layer.sort_by_cached_key(|&node| {
        let desired = average(&neighbors[node], |(other, off, own)| {
            4 * order[other] + off - own
        })
        .unwrap_or((4 * order[node]) as f64);
        (desired * 1024.0).round() as i64
    });
    for (position, &node) in layer.iter().enumerate() {
        order[node] = position as i64;
    }
}
