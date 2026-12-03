//! Comparison prototype. The two stages use one frozen MNA topology.
use super::{Device, Error, Kind, Sample, SearchOutcome, System, Variable, audit, constitutive};
use super::{SWITCH_EPSILON, rectifiers, right_limit, switch_sign};
use num_rational::BigRational as Q;
use num_traits::{One, Signed, ToPrimitive, Zero};

const GAMMA: f64 = 0.292_893_218_813_452_5;

struct Stage {
    negative: Vec<usize>,
    exact: Option<right_limit::Row>,
    rows: Option<audit::ExactRows>,
}

pub(super) fn select(
    devices: &mut [Device<'_>],
    system: &mut System,
    sample: Sample,
    search: &mut audit::Search,
) -> Result<(), Error> {
    let groups = rectifiers::groups(devices);
    let mut reduced = rectifiers::reduce(devices, &groups);
    let mut candidates = std::collections::BTreeSet::<Vec<bool>>::new();
    let mut rejected = Vec::new();
    loop {
        if !candidates.insert(reduced.iter().map(|d| d.conducting).collect()) {
            return Err(diagnostic(
                sample,
                &format!(
                    "endpoint mode cycle from {} s (rejected {})",
                    sample.interval_start,
                    rejected.join(", "),
                ),
            ));
        }
        let (one, two, time) = stages(devices, &reduced, &groups, system, sample, search)?;
        if let Some(&branch) = two.negative.first() {
            let d = &reduced[branch];
            let sign = switch_sign(d).expect("violated switch");
            let value = margin(d, sign, &system.rhs);
            let unit = if d.conducting { "A on" } else { "V off" };
            rejected.push(format!("{} {value:e} {unit}", d.id));
            reduced[branch].conducting = !reduced[branch].conducting;
        } else {
            rectifiers::restore(
                devices,
                &reduced,
                &groups,
                &mut system.rhs,
                two.exact.as_slice(),
            );
            accept(system, one, two, time, search);
            return Ok(());
        }
        if candidates.len() == 32 {
            return Err(diagnostic(sample, "endpoint mode search exhausted"));
        }
    }
}

pub(super) fn frozen(
    devices: &[Device<'_>],
    system: &mut System,
    sample: Sample,
    search: &mut audit::Search,
) -> Result<bool, Error> {
    let groups = rectifiers::groups(devices);
    let reduced = (!groups.is_empty()).then(|| rectifiers::reduce(devices, &groups));
    let (one, two, time) = stages(
        devices,
        reduced.as_deref().unwrap_or(devices),
        &groups,
        system,
        sample,
        search,
    )?;
    if !two.negative.is_empty() {
        return Ok(false);
    }
    if let Some(reduced) = &reduced {
        let mut physical = devices.to_vec();
        rectifiers::restore(
            &mut physical,
            reduced,
            &groups,
            &mut system.rhs,
            two.exact.as_slice(),
        );
        if physical
            .iter()
            .zip(devices)
            .any(|(left, right)| left.conducting != right.conducting)
        {
            return Ok(false);
        }
    }
    accept(system, one, two, time, search);
    Ok(true)
}

// Return a stage only after its fixed-topology electrical equations have a
// solution. Stage 1's complementarity is observed, and stage 2 controls the
// endpoint bracket. No stage writes the caller's storage or control state.
fn stages(
    physical: &[Device<'_>],
    devices: &[Device<'_>],
    groups: &[rectifiers::Group],
    system: &mut System,
    sample: Sample,
    search: &mut audit::Search,
) -> Result<((usize, usize), Stage, f64), Error> {
    let n = system.rhs.len();
    if super::cutsets::requires_coordinates(devices, n) {
        return Err(diagnostic(sample, "coupled winding coordinates"));
    }
    let h = sample.h;
    let diagonal = GAMMA * h;
    let first = Sample {
        time: if sample.time == sample.interval_start {
            // An existing edge seed uses a positive companion width but
            // samples the boundary source on both stages.
            sample.time
        } else {
            sample.interval_start + diagonal
        },
        h: diagonal,
        ..sample
    };
    let second = Sample {
        h: diagonal,
        ..sample
    };
    search.choices(devices);
    system.exact_endpoints.clear();
    system.winding_solution = None;
    let one = solve_stage(devices, system, first, search)?;
    let mut group_changes = 0;
    if !groups.is_empty() && one.negative.is_empty() {
        let mut labels = physical.to_vec();
        let mut physical_values = system.rhs.clone();
        rectifiers::restore(
            &mut labels,
            devices,
            groups,
            &mut physical_values,
            one.exact.as_slice(),
        );
        group_changes = labels
            .iter()
            .zip(physical)
            .enumerate()
            .filter(|(j, (a, b))| {
                a.conducting != b.conducting && groups.iter().any(|g| g.contains(*j))
            })
            .count();
    }
    let mut shifted = devices.to_vec();
    for (d, original) in shifted.iter_mut().zip(devices) {
        if let Kind::Storage(s) = &mut d.kind {
            let flow = match s.variable {
                Variable::Current => original.voltage(&system.rhs),
                Variable::Voltage => system.rhs[original.branch()],
            };
            s.state = ((1.0 - GAMMA) * h).mul_add(flow / s.scale, s.state);
            if !s.state.is_finite() {
                return Err(diagnostic(sample, "non-finite stage history"));
            }
        }
    }
    let mut two = solve_stage(&shifted, system, second, search)?;
    if two.negative.is_empty() && search.records_rows() {
        if let Some(x) = &two.exact {
            search.accept_exact(
                &shifted,
                second,
                two.rows.take(),
                &system.rhs,
                std::slice::from_ref(x),
            );
        } else {
            search.accept_f64(&shifted, second, system, false);
        }
        for (index, d) in shifted.iter().enumerate() {
            if let Some(storage) = d.storage() {
                let state = match storage.variable {
                    Variable::Current => system.rhs[d.branch()],
                    Variable::Voltage => {
                        if let Some(x) = &two.exact {
                            let node = |p: super::Node| p.map_or_else(Q::zero, |j| x[j].clone());
                            let esr = Q::from_float(d.series_resistance).expect("finite ESR");
                            (node(d.p) - node(d.n) - esr * &x[d.branch()])
                                .to_f64()
                                .ok_or_else(|| {
                                    diagnostic(sample, "non-finite capacitor endpoint")
                                })?
                        } else {
                            (diagonal / storage.scale)
                                .mul_add(system.rhs[d.branch()], storage.state)
                        }
                    }
                };
                if !state.is_finite() {
                    return Err(diagnostic(sample, "non-finite stage endpoint"));
                }
                system.exact_endpoints.push((index, state));
            }
        }
    }
    Ok(((one.negative.len(), group_changes), two, first.time))
}

fn accept(
    system: &mut System,
    stage_one: (usize, usize),
    two: Stage,
    time: f64,
    search: &mut audit::Search,
) {
    system.exact = two.exact.is_some();
    search.stage_one(time, stage_one.0, stage_one.1);
    search.outcome(SearchOutcome::StrictMargins);
}

fn solve_stage(
    devices: &[Device<'_>],
    system: &mut System,
    sample: Sample,
    search: &mut audit::Search,
) -> Result<Stage, Error> {
    search.f64_iteration();
    if system.solve_mode(devices, sample, false, search).is_ok()
        && system.rhs.iter().all(|x| x.is_finite())
        && !devices.iter().any(|d| {
            switch_sign(d).is_some_and(|sign| margin(d, sign, &system.rhs).abs() <= SWITCH_EPSILON)
                || d.needs_exact_endpoint(sample, &system.rhs)
        })
        && system.uncertified_row(search).is_none()
    {
        let negative = devices
            .iter()
            .enumerate()
            .filter(|(_, d)| switch_sign(d).is_some_and(|sign| margin(d, sign, &system.rhs) < 0.0))
            .map(|(j, _)| j)
            .collect();
        return Ok(Stage {
            negative,
            exact: None,
            rows: None,
        });
    }
    search.exact_start();
    search.exact_visit();
    let n = system.rhs.len();
    let mut equations = vec![vec![Q::zero(); n + 1]; n];
    constitutive::assemble_exact(&mut equations, devices, sample, None);
    let rows = audit::ExactRows::new(&equations, &[Q::one()], n);
    let mut basis = vec![None; n + 1];
    for row in equations {
        if right_limit::insert(&mut basis, row) == Some(n) {
            return Err(diagnostic(sample, "inconsistent stage rows"));
        }
    }
    let exact = if let Some(x) = basis[..n]
        .iter()
        .map(|row| row.as_ref().map(|row| -&row[n]))
        .collect::<Option<right_limit::Row>>()
    {
        x
    } else {
        // Common exact path can recover a unique physical solution from
        // floating potentials and tied switches in rank-deficient rows.
        match right_limit::candidate_at(devices, system, sample, false, None) {
            right_limit::Candidate::Valid {
                mut derivatives, ..
            } => derivatives.remove(0),
            _ => return Err(diagnostic(sample, "uncertified singular stage")),
        }
    };
    for (x, q) in system.rhs.iter_mut().zip(&exact) {
        *x = q
            .to_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| diagnostic(sample, "non-finite stage solution"))?;
    }
    if search.records_rows() && rows.uncertified_row(&system.rhs).is_some() {
        return Err(diagnostic(sample, "stage residual exceeds tolerance"));
    }
    let negative = devices
        .iter()
        .enumerate()
        .filter(|(_, d)| {
            switch_sign(d).is_some() && right_limit::rectifier_margin(d, &exact).is_negative()
        })
        .map(|(j, _)| j)
        .collect();
    Ok(Stage {
        negative,
        exact: Some(exact),
        rows: Some(rows),
    })
}

fn margin(device: &Device<'_>, sign: f64, x: &[f64]) -> f64 {
    sign * if device.conducting {
        x[device.branch()]
    } else {
        -device.voltage(x)
    }
}

fn diagnostic(sample: Sample, reason: &str) -> Error {
    Error::new(
        "insufficientPrecision",
        format!("SDIRK2 at {} s: {reason}", sample.time),
    )
}
