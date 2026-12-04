//! Taylor coefficients of a frozen discrete solution at positive zero.
//! Each storage row is affine in h after scaling inductive rows by h.
//! The determinant and the source-response numerators therefore have degree
//! at most the number of stores. Sine and cosine only multiply the RHS.
use super::*;

struct Response {
    denominator: Row,
    numerators: Vec<Row>,
}

pub(super) fn determinant(mut matrix: Vec<Row>) -> Q {
    let mut det = Q::one();
    for j in 0..matrix.len() {
        let Some(k) = (j..matrix.len()).find(|&k| !matrix[k][j].is_zero()) else {
            return Q::zero();
        };
        if k != j {
            matrix.swap(k, j);
            det = -det;
        }
        det *= &matrix[j][j];
        let (before, after) = matrix.split_at_mut(j + 1);
        let pivot = &before[j];
        for r in after {
            if r[j].is_zero() {
                continue;
            }
            let factor = &r[j] / &pivot[j];
            for k in j + 1..pivot.len() - 1 {
                r[k] -= &factor * &pivot[k];
            }
        }
    }
    det
}

pub(super) fn basis(k: usize, count: usize) -> Row {
    let mut result = vec![Q::one()];
    for other in (1..=count).filter(|j| *j != k) {
        let mut next = vec![Q::zero(); result.len() + 1];
        for (i, c) in result.iter().enumerate() {
            let weight = c / q(k as f64 - other as f64);
            next[i] -= &weight * q(other as f64);
            next[i + 1] += weight;
        }
        result = next;
    }
    result
}

fn regular_series(ds: &[Device<'_>], n: usize, at: f64, origin: Option<&Root>) -> Option<Vec<Row>> {
    let count = 1 + ds.iter().filter(|d| d.storage().is_some()).count();
    let reduction = crate::solver::dependent::active(ds, Sample::step(1., 0.))
        .then(|| crate::solver::dependent::Reduction::build(ds, n));
    let sources: Vec<_> = ds
        .iter()
        .filter_map(|d| {
            let Kind::Sine(a, f) = d.kind else {
                return None;
            };
            let phase = TAU * at * f;
            let coords = origin
                .and_then(|r| r.source(d))
                .unwrap_or_else(|| (q(a * phase.sin()), q(a * phase.cos())));
            Some((d.branch(), q(TAU * f), coords))
        })
        .collect();
    // Comparing two modes cross-multiplies their response polynomials.
    // An exponential polynomial of degree 2d with F frequencies satisfies
    // a constant-coefficient ODE of order (2d+1)(2F+1).
    let orders = (2 * count - 1) * (2 * sources.len() + 1) + count;
    let mut waves = vec![vec![Q::zero(); orders]; sources.len() + 1];
    waves[0][0] = Q::one();
    for (i, (_, omega, (v, c))) in sources.iter().enumerate() {
        let w = &mut waves[i + 1];
        w[0] = v.clone();
        w[1] = c * omega;
        for j in 2..orders {
            w[j] = -&w[j - 2] * omega * omega / q((j * (j - 1)) as f64);
        }
    }
    let quadratures = reduction.as_ref().is_some_and(|r| r.driven(ds));
    if quadratures {
        for (_, omega, (v, c)) in &sources {
            let mut w = vec![Q::zero(); orders];
            w[0] = c * omega;
            w[1] = -v * omega * omega;
            for j in 2..orders {
                w[j] = -&w[j - 2] * omega * omega / q((j * (j - 1)) as f64);
            }
            waves.push(w);
        }
    }
    let mut response = Response {
        denominator: vec![Q::zero(); count],
        numerators: vec![vec![Q::zero(); n]; orders],
    };
    for k in 1..=count {
        let h = q(k as f64);
        let sample = Sample::step(k as f64, 0.);
        let mut m = rows_from(ds, n, sample, origin);
        for (j, _, _) in &sources {
            m[*j][n] = Q::zero();
        }
        if quadratures {
            reduction.as_ref()?.forcing(ds, &mut m, |_| Q::zero(), -1.);
        }
        for d in ds {
            if d.storage().is_some_and(|s| s.variable == Variable::Current) {
                for v in &mut m[d.branch()] {
                    *v *= &h;
                }
            }
        }
        let det = determinant(m.clone());
        if det.is_zero() {
            return None;
        }
        let weights: Vec<_> = basis(k, count).into_iter().map(|v| v * &det).collect();
        for (c, w) in response.denominator.iter_mut().zip(&weights) {
            *c += w;
        }
        for (i, wave) in waves.iter().enumerate() {
            if i == 1 {
                for row in &mut m {
                    row[n] = Q::zero();
                }
            }
            if i > sources.len() {
                let branch = sources[i - sources.len() - 1].0;
                reduction.as_ref()?.forcing(
                    ds,
                    &mut m,
                    |j| q(f64::from(ds[j].branch() == branch)),
                    -1.,
                );
            } else if i > 0 {
                m[sources[i - 1].0][n] = -Q::one();
            }
            let x = solve(m.clone())?;
            for j in 0..orders {
                let factor: Q = weights
                    .iter()
                    .take(j + 1)
                    .enumerate()
                    .map(|(l, w)| w * &wave[j - l])
                    .sum();
                if !factor.is_zero() {
                    for (out, v) in response.numerators[j].iter_mut().zip(&x) {
                        *out += v * &factor;
                    }
                }
            }
            if i > 0 && i <= sources.len() {
                m[sources[i - 1].0][n] = Q::zero();
            }
        }
    }
    let d = response.denominator.iter().position(|v| !v.is_zero())?;
    if response.numerators[..d]
        .iter()
        .flatten()
        .any(|v| !v.is_zero())
    {
        return None;
    }
    let mut series: Vec<Row> = Vec::new();
    for (j, row) in response.numerators.into_iter().skip(d).enumerate() {
        let mut x = row;
        for (i, a) in response.denominator[d + 1..].iter().take(j).enumerate() {
            for (v, b) in x.iter_mut().zip(&series[j - i - 1]) {
                *v -= a * b;
            }
        }
        for v in &mut x {
            *v /= &response.denominator[d];
        }
        series.push(x);
    }
    Some(series)
}

/// Decide the mode that leaves `time` by the discrete margins at
/// positive zero. The accepted mode stays unless its own expansion has a
/// negative first coefficient and exactly one other mode is admissible with
/// one set of outputs. Anything else is left to the interval's
/// complementarity solve and its diagnostics. Returns whether the mode and
/// the instantaneous solution in `system` changed. `settled` tells that the
/// binary64 margins before the start were strict, so that no tie is expected.
pub(in crate::solver) fn departure(
    ds: &mut [Device<'_>],
    system: &mut super::super::System,
    time: f64,
    origin: Option<&Root>,
    settled: bool,
    work: &mut Work,
) -> bool {
    use crate::solver::{Phase257, diagnostic_257 as diag};
    let _phase = diag::scope(Phase257::Departure);
    let mut trace = diag::Departure::default();
    let before = *work;
    let started = diag::detailed().then(std::time::Instant::now);
    let changed = work.timed(|work| decide(ds, system, time, origin, settled, work, &mut trace));
    if let Some(started) = started {
        trace.record(time, started.elapsed(), changed, before, *work);
    }
    changed
}

fn decide(
    ds: &mut [Device<'_>],
    system: &mut super::super::System,
    time: f64,
    origin: Option<&Root>,
    settled: bool,
    work: &mut Work,
    trace: &mut crate::solver::diagnostic_257::Departure,
) -> bool {
    use super::super::{rectifiers, right_limit};
    let groups = rectifiers::groups(ds);
    let mut mode = rectifiers::reduce(ds, &groups);
    let switches: Vec<_> = mode
        .iter()
        .enumerate()
        .filter_map(|(j, d)| switch_sign(d).map(|_| j))
        .collect();
    let admissible = |mode: &[Device<'_>], rows: &[Row]| {
        switches.iter().all(|&j| {
            !rows
                .iter()
                .map(|x| margin(&mode[j], x))
                .find(|m| !m.is_zero())
                .is_some_and(|m| m.is_negative())
        })
    };
    let size = system.rhs.len();
    // The start constraints of the accepted mode settle every branch whose
    // margin is strictly signed there. With the stored state fixed,
    // passivity gives every admissible mode the same rectifier currents and
    // voltages at the start, so none of them relabels such a branch. Only
    // the branches tied at the start need the discrete expansion. A mode
    // that the start constraints reject tells nothing about its branches.
    let tied_at_start = |system: &mut super::super::System, work: &mut Work| -> Vec<usize> {
        work.exact_solves += 1;
        work.selected_exact_solves += 1;
        work.mode_candidate_visits += 1;
        let start = Sample::step(time, time);
        match right_limit::candidate_at(&mode, system, start, false, origin) {
            right_limit::Candidate::Valid { derivatives, .. } => switches
                .iter()
                .copied()
                .filter(|&j| margin(&mode[j], &derivatives[0]).is_zero())
                .collect(),
            _ => switches.clone(),
        }
    };
    // Either test alone can keep the accepted mode. Run the likelier first.
    let mut tied = None;
    if settled {
        let found = tied_at_start(system, work);
        if found.is_empty() {
            return false;
        }
        tied = Some(found);
    }
    // A singular or impulsive frozen step has no expansion to judge.
    work.exact_solves += 1;
    work.selected_exact_solves += 1;
    work.mode_candidate_visits += 1;
    if regular_series(&mode, size, time, origin).is_none_or(|x| {
        trace.series(&mode, &x, true);
        admissible(&mode, &x)
    }) {
        return false;
    }
    let tied = tied.unwrap_or_else(|| tied_at_start(system, work));
    if tied.is_empty() {
        return false;
    }
    let previous: Vec<_> = ds.iter().map(|d| d.conducting).collect();
    let kvl = crate::solver::dependent::active(&mode, Sample::step(1., 0.))
        .then(|| crate::solver::dependent::Reduction::build(&mode, size));
    let mut labels = vec![false; tied.len()];
    let mut selected: Option<(Vec<bool>, Vec<Row>)> = None;
    loop {
        for (&j, &on) in tied.iter().zip(&labels) {
            mode[j].conducting = on;
        }
        work.exact_solves += 1;
        work.mode_candidate_visits += 1;
        let compatible = kvl.as_ref().is_none_or(|old| {
            let proposed = crate::solver::dependent::Reduction::build(&mode, size);
            &proposed == old || proposed.conflict(&mode, time, origin).is_none()
        });
        work.selected_exact_solves += u64::from(compatible);
        if compatible
            && let Some(x) = regular_series(&mode, size, time, origin)
            && {
                trace.series(&mode, &x, false);
                admissible(&mode, &x)
            }
        {
            match &selected {
                Some((_, prior)) if right_limit::difference(prior, &x).is_some() => return false,
                Some(_) => {}
                None => selected = Some((labels.clone(), x)),
            }
        }
        let Some(bit) = labels.iter().position(|b| !b) else {
            break;
        };
        labels[..bit].fill(false);
        labels[bit] = true;
    }
    let Some((labels, x)) = selected else {
        return false;
    };
    for (&j, on) in tied.iter().zip(labels) {
        mode[j].conducting = on;
    }
    let mut values = x[0].iter().map(float).collect::<Vec<_>>();
    rectifiers::restore(ds, &mode, &groups, &mut values, &x);
    let changed = ds.iter().zip(previous).any(|(d, on)| d.conducting != on);
    if changed {
        system.rhs = values;
    }
    changed
}
