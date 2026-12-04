use super::commutation::Root;
use super::constitutive::Scalar;
use super::cutsets::bounds::Bound;
use super::right_limit::{Row, rectifier_margin};
use super::{Device, Kind, RecordQuantity, Sample, Variable, component_root, switch_sign};
use num_rational::BigRational as Q;
use num_traits::{Signed, ToPrimitive, Zero};
use std::sync::OnceLock;
use std::time::Instant;

pub(super) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("LITZSIM_GAUGE_REPLAY").is_some())
}

pub(super) struct InstantInput {
    pub started: Instant,
    entry: Vec<bool>,
}

impl InstantInput {
    pub fn new(devices: &[Device]) -> Self {
        Self {
            entry: devices.iter().map(|d| d.conducting).collect(),
            started: Instant::now(),
        }
    }

    pub fn onset(&self, devices: &[Device], series: &[Row]) -> bool {
        devices.iter().zip(&self.entry).any(|(d, &was_on)| {
            switch_sign(d).is_some()
                && d.conducting
                && !was_on
                && series
                    .iter()
                    .map(|r| rectifier_margin(d, r))
                    .find(|m| !m.is_zero())
                    .is_some_and(|m| m.is_positive())
        })
    }
}

fn nodes(devices: &[Device]) -> usize {
    devices.iter().filter_map(|d| d.branch).min().unwrap()
}

fn ends(d: &Device, ground: usize) -> (usize, usize) {
    (d.p.unwrap_or(ground), d.n.unwrap_or(ground))
}

fn held_current(d: &Device, instant: bool) -> bool {
    instant && d.storage().is_some_and(|s| s.variable == Variable::Current)
}

fn components(devices: &[Device], instant: bool, exclude: impl Fn(usize) -> bool) -> Vec<usize> {
    let ground = nodes(devices);
    let mut parents: Vec<_> = (0..=ground).collect();
    for (i, d) in devices.iter().enumerate() {
        if exclude(i)
            || d.is_open_switch()
            || held_current(d, instant)
            || matches!(
                d.kind,
                Kind::Voltmeter
                    | Kind::Resistance {
                        ohms: f64::INFINITY,
                        ..
                    }
            )
        {
            continue;
        }
        let (p, n) = ends(d, ground);
        let a = component_root(&mut parents, p);
        let b = component_root(&mut parents, n);
        parents[a.max(b)] = a.min(b);
    }
    (0..=ground)
        .map(|i| component_root(&mut parents, i))
        .collect()
}

fn is_cut(devices: &[Device], j: usize, parts: &[usize], held: Option<&Row>) -> bool {
    let ground = parts.len() - 1;
    let (p, n) = ends(&devices[j], ground);
    parts[p] != parts[n]
        && held.is_none_or(|y| {
            !devices.iter().any(|d| {
                if !held_current(d, true) || y[d.branch()].is_zero() {
                    return false;
                }
                // A prescribed nonzero current could balance the removed edge.
                let (a, b) = ends(d, ground);
                parts[a] != parts[b]
                    && [parts[a], parts[b]]
                        .iter()
                        .any(|r| *r != parts[ground] && (*r == parts[p] || *r == parts[n]))
            })
        })
}

fn bound(exact: &Q) -> Bound {
    let value = exact.to_f64().unwrap();
    match Q::from_float(value).unwrap().cmp(exact) {
        std::cmp::Ordering::Equal => Bound::raw(value),
        std::cmp::Ordering::Less => Bound {
            value,
            lo: value,
            hi: value.next_up(),
        },
        std::cmp::Ordering::Greater => Bound {
            value,
            lo: value.next_down(),
            hi: value,
        },
    }
}

#[derive(Clone, Copy)]
struct Edge {
    branch: usize,
    a: usize,
    k: usize,
    w: Bound,
}

// The active inequalities x[a]-x[k]=w form a forest after dropping
// redundant equalities. Walk each tree, masking one edge for the KKT test.
fn traverse(
    start: usize,
    h: Bound,
    active: &[Edge],
    omit: Option<usize>,
    relative: &mut [Option<Bound>],
) -> bool {
    let mut queue = vec![start];
    relative[start] = Some(h);
    let mut visited = 0;
    let mut degree = 0;
    while let Some(i) = queue.pop() {
        visited += 1;
        for (j, e) in active.iter().enumerate() {
            if omit == Some(j) {
                continue;
            }
            let (next, increment) = if e.a == i {
                (e.k, -e.w)
            } else if e.k == i {
                (e.a, e.w)
            } else {
                continue;
            };
            degree += 1;
            if relative[next].is_none() {
                relative[next] = Some(relative[i].unwrap() + increment);
                queue.push(next);
            }
        }
    }
    degree == 2 * (visited - 1)
}

fn representative(
    parts: &[usize],
    offsets: &[Bound],
    edges: &[Edge],
) -> Result<Vec<Bound>, &'static str> {
    let ground_node = parts.len() - 1;
    let ground = parts[ground_node];
    let size = parts.len();
    let components: Vec<_> = (0..size).filter(|&i| parts[i] == i).collect();
    for forward in [true, false] {
        let mut reachable = vec![false; size];
        reachable[ground] = true;
        for _ in 1..components.len() {
            for e in edges {
                let (a, k) = if forward { (e.a, e.k) } else { (e.k, e.a) };
                reachable[a] |= reachable[k];
            }
        }
        if components.iter().any(|&i| !reachable[i]) {
            return Err("unbounded");
        }
    }
    for mask in 0..(1usize << edges.len()) {
        if mask.count_ones() as usize >= components.len() {
            continue;
        }
        let active: Vec<_> = edges
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(i, e)| (mask & (1 << i) != 0).then_some(e))
            .collect();
        let mut delta = vec![None; size];
        let mut forest = true;
        for start in std::iter::once(ground).chain(components.iter().copied()) {
            if delta[start].is_some() {
                continue;
            }
            let mut relative = vec![None; size];
            if !traverse(start, Bound::raw(0.), &active, None, &mut relative) {
                forest = false;
                break;
            }
            let origin = if start == ground {
                Bound::raw(0.)
            } else {
                let mut sum = Bound::raw(0.);
                let mut count = 0;
                for (&p, &offset) in parts[..ground_node].iter().zip(offsets) {
                    if let Some(r) = relative[p] {
                        sum = sum + offset + r;
                        count += 1;
                    }
                }
                -sum / Bound::raw(f64::from(count))
            };
            for (i, r) in relative.into_iter().enumerate() {
                if let Some(r) = r {
                    delta[i] = Some(origin + r);
                }
            }
        }
        if !forest
            || edges
                .iter()
                .any(|e| (e.w + delta[e.k].unwrap() + -delta[e.a].unwrap()).hi < 0.)
        {
            continue;
        }
        let values: Vec<_> = offsets
            .iter()
            .zip(parts)
            .map(|(&offset, &p)| offset + delta[p].unwrap())
            .collect();
        let minimum = active.iter().enumerate().all(|(j, e)| {
            let mut side = vec![None; size];
            traverse(e.a, Bound::raw(0.), &active, Some(j), &mut side);
            let contains_ground = side[ground].is_some();
            if contains_ground {
                side.fill(None);
                traverse(e.k, Bound::raw(0.), &active, Some(j), &mut side);
            }
            let gradient = parts[..ground_node]
                .iter()
                .zip(&values)
                .filter(|(i, _)| side[**i].is_some())
                .fold(Bound::raw(0.), |g, (_, &v)| g + v);
            // The experimental point estimate uses the central gradient.
            // This sign alone is not a certified right-derivative sign.
            if contains_ground {
                gradient.value >= 0.
            } else {
                gradient.value <= 0.
            }
        });
        if minimum {
            return Ok(values);
        }
    }
    Err("no-point")
}

pub(super) fn observe(
    devices: &[Device],
    sample: Sample,
    series: &[Row],
    reference: &[f64],
    kind: &str,
    exact_ns: u128,
    onset: bool,
    event: Option<&Root>,
) {
    // The primary graph holds the winding voltage difference as an invariant
    // (as potential.rs does). The zero-order-only control drops that edge.
    let instant = kind == "margin-zero-order";
    let row = &series[0];
    let ground = nodes(devices);
    let v = |i: usize| {
        row.get(i)
            .filter(|_| i < ground)
            .cloned()
            .unwrap_or_else(Q::zero)
    };
    let ties: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            let (p, n) = ends(d, ground);
            (switch_sign(d).is_some() && row[d.branch()].is_zero() && v(p) == v(n)).then_some(i)
        })
        .collect();
    // Conditional replay input: remove the exact solution's absolute phase
    // in each island. No floating absolute voltage reaches the minimizer.
    let parts = components(devices, instant, |j| ties.contains(&j));
    let nonzero_germ = ties
        .iter()
        .copied()
        .filter(|&j| {
            series[1..]
                .iter()
                .any(|r| !r[devices[j].branch()].is_zero())
        })
        .collect::<Vec<_>>();
    let offsets = (0..ground)
        .map(|i| {
            let anchor = if parts[i] == parts[ground] {
                ground
            } else {
                parts[i]
            };
            bound(&(v(i) - v(anchor)))
        })
        .chain(std::iter::once(Bound::raw(0.)))
        .collect::<Vec<_>>();
    let held = row[ground..].iter().map(bound).collect::<Vec<_>>();
    let started = Instant::now();
    let failed_cuts: Vec<_> = ties
        .iter()
        .copied()
        .filter(|&j| {
            let label = &devices[j];
            let graph = if label.conducting {
                components(devices, instant, |i| i == j)
            } else {
                parts.clone()
            };
            !is_cut(devices, j, &graph, instant.then_some(row))
        })
        .map(|i| devices[i].id)
        .collect();
    let a = !ties.is_empty() && failed_cuts.is_empty();
    let edges = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            let sign = switch_sign(d)?;
            if d.conducting && !ties.contains(&i) {
                return None;
            }
            let (p, n) = ends(d, ground);
            let (p, n) = if sign > 0. { (p, n) } else { (n, p) };
            (parts[p] != parts[n]).then_some(Edge {
                branch: i,
                a: parts[p],
                k: parts[n],
                w: offsets[n] + -offsets[p],
            })
        })
        .collect::<Vec<_>>();
    let output = representative(&parts, &offsets, &edges);
    let strict = output.as_ref().map(|x| {
        devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                let sign = switch_sign(d)?;
                if ties.contains(&i) {
                    return None;
                }
                let (p, n) = ends(d, ground);
                let margin = if d.conducting {
                    held[d.branch() - ground]
                } else {
                    x[n] + -x[p]
                };
                let margin = if sign > 0. { margin } else { -margin };
                (margin.lo <= 0. || !margin.lo.is_finite()).then_some(d.id)
            })
            .collect::<Vec<_>>()
    });
    let replay_ns = started.elapsed().as_nanos();
    let c = strict.as_ref().is_ok_and(Vec::is_empty);
    let mut channels = Vec::new();
    let mut different_nodes = Vec::new();
    let mut max_node_delta: f64 = 0.;
    let b = output.as_ref().is_ok_and(|x| {
        let mut eval: Vec<_> = x[..ground].iter().map(|v| v.value).collect();
        for (i, (&y, &z)) in eval.iter().zip(reference).enumerate() {
            if y.to_bits() != z.to_bits() {
                different_nodes.push(i);
                max_node_delta = max_node_delta.max((y - z).abs());
            }
        }
        eval.extend(held.iter().map(|m| m.value));
        for d in devices {
            for (quantity, suffix) in [
                (RecordQuantity::Voltage, "V"),
                (RecordQuantity::Current, "A"),
            ] {
                if d.record.enabled(quantity) {
                    let y = d.signal(quantity, &eval);
                    let z = d.signal(quantity, reference);
                    if y.to_bits() != z.to_bits() {
                        channels.push(format!("{}_{suffix}:{:.17e}", d.id, (y - z).abs()));
                    }
                }
            }
        }
        different_nodes.is_empty()
    });
    let ids = |s: &[usize]| {
        s.iter()
            .map(|&i| devices[i].id)
            .collect::<Vec<_>>()
            .join(",")
    };
    let topology = edges.iter().map(|e| e.branch).collect::<Vec<_>>();
    eprintln!(
        "G276 row {kind} {:.17e} {:.17e} {a} {b} {c} {onset} {} {exact_ns} {replay_ns} {} {} {} {} {} {} {max_node_delta:.17e} {}",
        sample.time,
        sample.interval_start,
        event.is_some(),
        log_list(ids(&ties)),
        log_list(failed_cuts.join(",")),
        strict.map_or_else(|reason| reason.to_string(), |v| log_list(v.join(","))),
        log_list(ids(&topology)),
        log_list(
            different_nodes
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        log_list(channels.join(",")),
        log_list(ids(&nonzero_germ)),
    );
}

fn log_list(list: String) -> String {
    if list.is_empty() { "-".into() } else { list }
}

pub(super) fn natural(mode: &mut [Device], root: &Root, sample: Sample, first: bool) {
    if first {
        for &j in &root.arrival_changes {
            mode[j].conducting = !mode[j].conducting;
        }
    }
    let before = mode.iter().map(|d| d.conducting).collect::<Vec<_>>();
    let mut changes = root.arrival_changes.clone();
    changes.extend_from_slice(&root.branches);
    if changes.is_empty() {
        return;
    }
    let was_cut: Vec<_> = changes
        .iter()
        .map(|&j| is_cut(mode, j, &components(mode, false, |i| i == j), None))
        .collect();
    for &j in &changes {
        mode[j].conducting = !mode[j].conducting;
    }
    let mut gauge = true;
    let mut onset = false;
    for (&j, was_cut) in changes.iter().zip(was_cut) {
        let now_cut = is_cut(mode, j, &components(mode, false, |i| i == j), None);
        let cut_when_closed = if mode[j].conducting { now_cut } else { was_cut };
        let branch = mode[j].branch();
        gauge &= cut_when_closed && root.left[branch].is_zero() && root.right[branch] == 0.;
        onset |= !before[j] && mode[j].conducting && !cut_when_closed;
    }
    eprintln!(
        "G276 event {:.17e} {:.17e} {gauge} {onset} {}",
        sample.time,
        sample.interval_start,
        changes
            .iter()
            .map(|&j| mode[j].id)
            .collect::<Vec<_>>()
            .join(",")
    );
}

pub(super) fn split(
    devices: &[Device],
    departure: &[bool],
    arrival: &[Device],
    sample: Sample,
    switching: bool,
    changed: usize,
) {
    if changed == 0 {
        return;
    }
    let mut left = arrival.to_vec();
    for (d, &on) in left.iter_mut().zip(departure) {
        d.conducting = on;
    }
    let right = if switching { arrival } else { devices };
    let mut gauge = true;
    let mut onset = false;
    let mut labels = Vec::new();
    for (from, to) in [(left.as_slice(), arrival), (arrival, right)] {
        for (j, (l, r)) in from.iter().zip(to).enumerate() {
            if l.conducting == r.conducting {
                continue;
            }
            labels.push(l.id);
            let closed = if r.conducting { to } else { from };
            let cut = is_cut(closed, j, &components(closed, false, |i| i == j), None);
            gauge &= cut;
            onset |= r.conducting && !cut;
        }
    }
    assert_eq!(changed, labels.len());
    eprintln!(
        "G276 event {:.17e} {:.17e} {gauge} {onset} {}",
        sample.time,
        sample.interval_start,
        labels.join(",")
    );
}
