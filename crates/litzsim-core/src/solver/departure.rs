//! Child of solver::commutation. Computes fixed-mode departure coefficients.
//! Taylor coefficients of a frozen discrete solution at positive zero.
//! Each storage row is affine in h after scaling inductive rows by h.
//! The determinant and the source-response numerators therefore have degree
//! at most the number of stores. Sine and cosine only multiply the RHS.
use super::*;
use crate::solver::right_limit::{
    dot,
    series::{Cache, DeparturePlan, DepartureRows},
};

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

fn regular_series(
    ds: &[Device<'_>],
    n: usize,
    at: f64,
    origin: Option<&Root>,
    cache: &mut Cache,
) -> Option<Vec<Row>> {
    let count = 1 + ds.iter().filter(|d| d.storage().is_some()).count();
    let reduction = crate::solver::dependent::active(ds, Sample::step(1., 0.))
        .then(|| crate::solver::dependent::Reduction::build(ds, n));
    let sources: Vec<_> = ds
        .iter()
        .filter_map(|d| {
            let Kind::Sine(a, f, b) = d.kind else {
                return None;
            };
            let coords = origin.and_then(|r| r.source(d)).unwrap_or_else(|| {
                let (v, c) = crate::solver::sine_pair(a, f, b, at);
                (q(v), q(c))
            });
            Some((d.branch(), q(TAU * f), coords))
        })
        .collect();
    // Comparing two modes cross-multiplies their response polynomials.
    // An exponential polynomial of degree 2d with F frequencies satisfies
    // a constant-coefficient ODE of order (2d+1)(2F+1).
    let orders = (2 * count - 1) * (2 * sources.len() + 1) + count;
    let quadratures = reduction.as_ref().is_some_and(|r| r.driven(ds));
    // Without a sinusoid only the polynomial RHS contributes. Evaluate it
    // directly instead of constructing a transfer for all RHS coordinates.
    // Also bound the size of each stored transfer.
    if !sources.is_empty() && n <= 32 && count <= 4 && sources.len() <= 2 {
        let mut coordinates = Vec::new();
        let samples = (1..=count)
            .map(|k| {
                let mut matrix =
                    sample_rows(ds, n, k, origin, &sources, reduction.as_ref(), quadratures);
                coordinates.extend(matrix.iter_mut().map(|row| row.pop().unwrap()));
                matrix
            })
            .collect();
        let quadratures = if let Some(reduction) = reduction.as_ref().filter(|_| quadratures) {
            sources
                .iter()
                .map(|(branch, _, _)| {
                    let mut rhs = vec![vec![Q::zero(); n + 1]; n];
                    reduction.forcing(
                        ds,
                        &mut rhs,
                        |j| q(f64::from(ds[j].branch() == *branch)),
                        -1.,
                    );
                    rhs.into_iter().map(|mut row| row.pop().unwrap()).collect()
                })
                .collect()
        } else {
            Vec::new()
        };
        coordinates.extend(
            sources
                .iter()
                .flat_map(|(_, _, (v, c))| [v.clone(), c.clone()]),
        );
        let rows = DepartureRows {
            samples,
            tones: sources
                .into_iter()
                .map(|(branch, omega, _)| (branch, omega))
                .collect(),
            quadratures,
        };
        return cache
            .departure(ds, rows, |rows| transfer(rows, orders))?
            .evaluate(&coordinates);
    }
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
        let mut m = sample_rows(ds, n, k, origin, &sources, reduction.as_ref(), quadratures);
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

type Source = (usize, Q, (Q, Q));

fn sample_rows(
    ds: &[Device<'_>],
    n: usize,
    k: usize,
    origin: Option<&Root>,
    sources: &[Source],
    reduction: Option<&crate::solver::dependent::Reduction>,
    quadratures: bool,
) -> Vec<Row> {
    let h = q(k as f64);
    let mut matrix = rows_from(ds, n, Sample::step(k as f64, 0.), origin);
    for (branch, _, _) in sources {
        matrix[*branch][n] = Q::zero();
    }
    if let Some(reduction) = reduction.filter(|_| quadratures) {
        reduction.forcing(ds, &mut matrix, |_| Q::zero(), -1.);
    }
    for d in ds {
        if d.storage().is_some_and(|s| s.variable == Variable::Current) {
            for v in &mut matrix[d.branch()] {
                *v *= &h;
            }
        }
    }
    matrix
}

fn transfer(rows: &DepartureRows, orders: usize) -> Option<DeparturePlan> {
    let count = rows.samples.len();
    let n = rows.samples[0].len();
    let mut denominator = vec![Q::zero(); count];
    let mut samples = Vec::new();
    for (i, sample) in rows.samples.iter().enumerate() {
        // The determinant helper expects an unused final column.
        let det = determinant(
            sample
                .iter()
                .cloned()
                .map(|mut row| {
                    row.push(Q::zero());
                    row
                })
                .collect(),
        );
        if det.is_zero() {
            return None;
        }
        let weights: Row = basis(i + 1, count).into_iter().map(|x| x * &det).collect();
        for (a, b) in denominator.iter_mut().zip(&weights) {
            *a += b;
        }
        // The RHS uses the same homogeneous sign convention as solve().
        let mut eliminated = vec![None; n];
        for (j, coefficients) in sample.iter().enumerate() {
            let mut row = coefficients.clone();
            row.resize(2 * n, Q::zero());
            row[n + j] = -Q::one();
            insert(&mut eliminated, row);
        }
        let inverse: Vec<Row> = eliminated
            .into_iter()
            .map(|row| row.unwrap().split_off(n))
            .collect();
        samples.push((weights, inverse));
    }
    let poles = denominator.iter().position(|v| !v.is_zero())?;
    let divide = |mut coefficients: Row| {
        coefficients.resize(orders, Q::zero());
        // Keep the coefficients below the first nonzero determinant term
        // for the regularity test on the current RHS.
        for j in poles..orders {
            let (before, current) = coefficients.split_at_mut(j);
            for (a, b) in denominator[poles + 1..]
                .iter()
                .zip(before[poles..].iter().rev())
            {
                if !a.is_zero() && !b.is_zero() {
                    current[0] -= a * b;
                }
            }
            current[0] /= &denominator[poles];
        }
        coefficients
    };
    let wave = |omega: &Q, cosine: bool| {
        let mut wave = vec![Q::zero(); orders + 1];
        if cosine {
            wave[1] = omega.clone();
        } else {
            wave[0] = Q::one();
        }
        for j in 2..=orders {
            wave[j] = -&wave[j - 2] * omega * omega / q((j * (j - 1)) as f64);
        }
        wave
    };
    let convolve = |weights: &Row, wave: &[Q]| {
        divide(
            (0..orders)
                .map(|j| {
                    weights
                        .iter()
                        .take(j + 1)
                        .zip(wave[..=j].iter().rev())
                        .filter(|(a, b)| !a.is_zero() && !b.is_zero())
                        .map(|(a, b)| a * b)
                        .sum()
                })
                .collect(),
        )
    };
    let mut forms = vec![vec![vec![Q::zero(); n * count + 2 * rows.tones.len()]; n]; orders];
    for (i, (weights, inverse)) in samples.iter().enumerate() {
        let base = divide(weights.clone());
        for (order, weight) in forms.iter_mut().zip(base) {
            if !weight.is_zero() {
                for (out, row) in order.iter_mut().zip(inverse) {
                    for (term, gain) in out[i * n..][..n].iter_mut().zip(row) {
                        if !gain.is_zero() {
                            *term = gain * &weight;
                        }
                    }
                }
            }
        }
        for (j, (branch, omega)) in rows.tones.iter().enumerate() {
            let forcing = rows.quadratures.get(j);
            let slopes =
                forcing.map(|rhs| inverse.iter().map(|row| dot(row, rhs)).collect::<Row>());
            for (k, cosine) in [false, true].into_iter().enumerate() {
                let wave = wave(omega, cosine);
                let sine = convolve(weights, &wave[..orders]);
                let derivative = forcing.map(|_| {
                    let dw: Row = wave[1..]
                        .iter()
                        .enumerate()
                        .map(|(j, a)| a * q((j + 1) as f64))
                        .collect();
                    convolve(weights, &dw)
                });
                for (l, (order, sine)) in forms.iter_mut().zip(sine).enumerate() {
                    for (m, (out, row)) in order.iter_mut().zip(inverse).enumerate() {
                        let term = &mut out[n * count + 2 * j + k];
                        if !sine.is_zero() && !row[*branch].is_zero() {
                            *term -= &row[*branch] * &sine;
                        }
                        if let Some((derivative, slopes)) = derivative.as_ref().zip(slopes.as_ref())
                            && !derivative[l].is_zero()
                            && !slopes[m].is_zero()
                        {
                            *term += &slopes[m] * &derivative[l];
                        }
                    }
                }
            }
        }
    }
    Some(DeparturePlan::new(forms, poles))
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
    cache: &mut Cache,
) -> bool {
    work.timed(|work| decide(ds, system, time, origin, settled, work, cache))
}

fn decide(
    ds: &mut [Device<'_>],
    system: &mut super::super::System,
    time: f64,
    origin: Option<&Root>,
    settled: bool,
    work: &mut Work,
    cache: &mut Cache,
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
    if regular_series(&mode, size, time, origin, cache).is_none_or(|x| admissible(&mode, &x)) {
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
            && let Some(x) = regular_series(&mode, size, time, origin, cache)
            && admissible(&mode, &x)
        {
            match &selected {
                Some((_, prior)) if right_limit::difference(prior.iter(), x.iter()).is_some() => {
                    return false;
                }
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
    rectifiers::restore(ds, &mode, &groups, &mut values, x.iter());
    let changed = ds.iter().zip(previous).any(|(d, on)| d.conducting != on);
    if changed {
        system.rhs = values;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_departure_rechecks_poles_with_current_rhs_and_source() {
        let mut cache = Cache::default();
        let rows = || DepartureRows {
            samples: vec![vec![vec![q(1.)]], vec![vec![q(2.)]]],
            tones: vec![(0, q(2.))],
            quadratures: Vec::new(),
        };
        let plan = cache
            .departure(&[], rows(), |rows| transfer(rows, 4))
            .unwrap();
        // h*x = 3*h + v*cos(2*h) + c*sin(2*h) - v.
        assert_eq!(
            plan.evaluate(&[q(2.), q(-1.), q(5.), q(7.)]).unwrap(),
            vec![vec![q(17.)], vec![q(-10.)], vec![q(-28.) / q(3.)]],
        );
        let plan = cache
            .departure(&[], rows(), |_| panic!("same structure"))
            .unwrap();
        assert_eq!(
            plan.evaluate(&[q(-6.), q(-9.), q(-3.), q(11.)]).unwrap(),
            vec![vec![q(25.)], vec![q(6.)], vec![q(-44.) / q(3.)]],
        );
        assert!(plan.evaluate(&[q(-6.), q(-9.), q(-2.), q(11.)]).is_none());
    }
}
