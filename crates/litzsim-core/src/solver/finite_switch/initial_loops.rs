//! At startup an ideal voltage loop has one redundant voltage equation.
//! Keep the tree equations and replace each consistent capacitor chord by
//! the derivative of its fundamental loop. The branch KCL columns stay put.
use super::{Device, Kind, Variable, component_root, factor::MatrixBuffer};

#[derive(Clone, Copy)]
struct Edge {
    to: usize,
    device: usize,
    sign: f64,
}

fn path(tree: &[Vec<Edge>], start: usize, end: usize) -> Option<Vec<Edge>> {
    let mut parent = vec![None; tree.len()];
    let mut stack = vec![start];
    while let Some(node) = stack.pop() {
        if node == end {
            let mut edges = Vec::new();
            let mut at = end;
            while let Some((from, edge)) = parent[at] {
                edges.push(edge);
                at = from;
            }
            return Some(edges);
        }
        for &edge in &tree[node] {
            if edge.to != start && parent[edge.to].is_none() {
                parent[edge.to] = Some((node, edge));
                stack.push(edge.to);
            }
        }
    }
    None
}

pub(super) fn stamp(
    devices: &[Device],
    width: f64,
    mut matrix: Option<&mut MatrixBuffer>,
    rhs: &mut [f64],
) {
    let ground = rhs.len();
    let mut roots: Vec<_> = (0..=ground).collect();
    let mut tree = vec![Vec::new(); ground + 1];
    // Take sources and wires first. A loop made solely of those still
    // has no defined circulating current and keeps its existing diagnosis.
    for capacitors in [false, true] {
        for (index, d) in devices.iter().enumerate() {
            let capacitance = match d.kind {
                Kind::Dc(_) | Kind::Sine(..) | Kind::Ammeter if !capacitors => None,
                Kind::Storage(s) if capacitors && s.variable == Variable::Voltage => Some(s.scale),
                _ => continue,
            };
            if d.series_resistance != 0. {
                continue;
            }
            let p = d.p.unwrap_or(ground);
            let n = d.n.unwrap_or(ground);
            let a = component_root(&mut roots, p);
            let b = component_root(&mut roots, n);
            if a != b {
                roots[a] = b;
                tree[p].push(Edge {
                    to: n,
                    device: index,
                    sign: 1.,
                });
                tree[n].push(Edge {
                    to: p,
                    device: index,
                    sign: -1.,
                });
                continue;
            }
            let Some(c) = capacitance else { continue };
            let edges = path(&tree, n, p).expect("connected tree vertices");
            let row = d.branch();
            // Tree rows always retain their original voltage RHS.
            let mut residual = rhs[row];
            let mut magnitude = residual.abs();
            let mut additions = 0.;
            let mut slope = 0.;
            let mut scale = c;
            for edge in &edges {
                let device = &devices[edge.device];
                let voltage = rhs[device.branch()];
                if voltage != 0. && magnitude != 0. {
                    additions += 1.;
                }
                residual += edge.sign * voltage;
                magnitude += voltage.abs();
                match device.kind {
                    Kind::Sine(a, frequency, _) => {
                        slope += edge.sign * a * std::f64::consts::TAU * frequency;
                    }
                    Kind::Storage(s) => scale = scale.min(s.scale),
                    _ => {}
                }
            }
            // Another constraint may still require the BE probe. Its loop
            // sum already gives sum(sign * i/C) = 0 for a stationary source.
            // Preserve that system, including its roundoff and warnings.
            if width > 0. && slope == 0. {
                continue;
            }
            // Allow 4ε per term for radians, sin and amplitude rounding, plus ε per nonzero addition.
            if residual.abs() > (4. + additions) * f64::EPSILON * magnitude
                || !magnitude.is_finite()
                || !(scale * slope).is_finite()
            {
                continue;
            }
            // Scale by the smallest C so every current coefficient is at most one.
            rhs[row] = -scale * slope;
            if let Some(a) = matrix.as_deref_mut() {
                a.clear_equation(row);
                a.add(row, row, scale / c);
                for edge in edges {
                    let device = &devices[edge.device];
                    if let Kind::Storage(s) = device.kind {
                        a.add(row, device.branch(), edge.sign * scale / s.scale);
                    }
                }
            }
        }
    }
}
