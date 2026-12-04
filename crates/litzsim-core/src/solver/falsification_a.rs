//! #272 shadow replay. Preprocess a degree-reduced pencil, then use binary64
//! for the secant and differentiation. Reuse the exact determinant and tied
//! start sign checks, then use a one-point recovery, audit and restart.
use super::*;
use crate::solver::{constitutive::Scalar, cutsets::bounds::Bound};
use std::cell::Cell;

thread_local! { pub(crate) static ENABLED: Cell<bool> = const { Cell::new(false) }; }

fn interval(lo: f64, hi: f64) -> Bound {
    Bound {
        value: lo + (hi - lo) * 0.5,
        lo,
        hi,
    }
}

fn enclosure(lo: &Q, hi: &Q) -> Bound {
    let l = float(lo);
    let r = float(hi);
    interval(
        if q(l) > *lo { l.next_down() } else { l },
        if q(r) < *hi { r.next_up() } else { r },
    )
}

fn point(x: &Q) -> Bound {
    let b = enclosure(x, x);
    Bound {
        value: float(x),
        ..b
    }
}

type Packed = Vec<Vec<Bound>>;

fn pack(form: &Form) -> Packed {
    form.iter().map(|p| p.iter().map(point).collect()).collect()
}

// Strip harmless positive powers of elapsed time from margin numerators.
fn normalize(form: &mut Form, length: &Q) {
    let degree = form
        .iter()
        .filter_map(|p| p.iter().position(|c| !c.is_zero()))
        .min();
    let Some(degree) = degree else { return };
    for p in form.iter_mut() {
        p.drain(..degree.min(p.len()));
        let mut power = Q::one();
        for c in p {
            *c *= &power;
            power *= length;
        }
    }
    let divisor = form.iter().flatten().find(|c| !c.is_zero()).unwrap().abs();
    for c in form.iter_mut().flatten() {
        *c /= &divisor;
    }
}

#[derive(Clone, Copy)]
struct Jet([Bound; 3]);

impl Jet {
    fn mul(self, b: Self) -> Self {
        let [a, da, dda] = self.0;
        let [b, db, ddb] = b.0;
        Self([
            a * b,
            da * b + a * db,
            dda * b + Bound::raw(2.) * da * db + a * ddb,
        ])
    }
}

struct Phases(Vec<([Bound; 2], Bound)>);

impl Phases {
    fn new(trial: &Trial, length: &Q) -> Option<Self> {
        trial
            .tones
            .iter()
            .map(|tone| {
                let sc = tone
                    .components(&trial.start, &Q::zero(), 112)
                    .map(|(l, r)| enclosure(&l, &r));
                let w = point(&(q(tone.f) * length)) * interval(TAU.next_down(), TAU.next_up());
                (w.lo >= -0.1 && w.hi <= 0.1).then_some((sc, w))
            })
            .collect::<Option<Vec<_>>>()
            .map(Self)
    }

    fn at(&self, x: Bound) -> Vec<Jet> {
        let z = Bound::raw(0.);
        let one = Bound::raw(1.);
        let mut phase = vec![Jet([one, z, z])];
        for &([s0, c0], w) in &self.0 {
            let a = x * w;
            let a2 = a * a;
            // sin(a)=a*sinc(a); cos(a)=1+O(a²). Taylor remainder is
            // bounded by the next term for |a| <= 0.1 (outward intervals).
            let sinc = one
                + a2 * (-one / Bound::raw(6.)
                    + a2 * (one / Bound::raw(120.)
                        + a2 * (-one / Bound::raw(5040.)
                            + a2 * (one / Bound::raw(362880.)
                                + a2 * (-one / Bound::raw(39916800.)
                                    + a2 * (one / Bound::raw(6227020800.)
                                        + a2 * interval(-8e-13, 8e-13)))))));
            let delta_c = a2
                * (-one / Bound::raw(2.)
                    + a2 * (one / Bound::raw(24.)
                        + a2 * (-one / Bound::raw(720.)
                            + a2 * (one / Bound::raw(40320.)
                                + a2 * (-one / Bound::raw(3628800.)
                                    + a2 * (one / Bound::raw(479001600.)
                                        + a2 * interval(-1.2e-11, 1.2e-11)))))));
            let sine = s0 + (c0 * (a * sinc) + s0 * delta_c);
            let cosine = c0 + (-s0 * (a * sinc) + c0 * delta_c);
            phase.push(Jet([sine, w * cosine, -(w * w * sine)]));
            phase.push(Jet([cosine, -(w * sine), -(w * w * cosine)]));
        }
        phase
    }
}

fn evaluate_jet(form: &Packed, phases: &Phases, x: Bound) -> Jet {
    let zero = Bound::raw(0.);
    let variable = Jet([x, Bound::raw(1.), zero]);
    let mut sum = [zero; 3];
    for (poly, phase) in form.iter().zip(phases.at(x)) {
        let mut jet = Jet([zero; 3]);
        for &c in poly.iter().rev() {
            jet = variable.mul(jet);
            jet.0[0] = jet.0[0] + c;
        }
        for (out, v) in sum.iter_mut().zip(jet.mul(phase).0) {
            *out = *out + v;
        }
    }
    Jet(sum)
}

fn representative(form: &Packed, phases: &Phases, x: f64) -> f64 {
    form.iter()
        .zip(phases.at(Bound::raw(x)))
        .map(|(p, phase)| {
            p.iter().rev().fold(0_f64, |y, a| y.mul_add(x, a.value)) * phase.0[0].value
        })
        .sum()
}

fn covered(form: &Packed, phase: &Phases, end: f64, start_sign: bool) -> bool {
    let range = evaluate_jet(form, phase, interval(0., end)).0;
    if range[0].lo >= 0. {
        return true;
    }
    let initial = evaluate_jet(form, phase, Bound::raw(0.)).0;
    let terminal = evaluate_jet(form, phase, Bound::raw(end)).0;
    (start_sign && (range[1].lo >= 0. || (range[2].lo >= 0. && initial[1].lo >= 0.)))
        || (range[1].hi <= 0. && terminal[0].lo >= 0.)
}

fn secant(form: &Packed, phase: &Phases) -> Option<f64> {
    let (mut l, mut r) = (0., 1.);
    let (mut a, mut b) = (
        representative(form, phase, l),
        representative(form, phase, r),
    );
    // A tied launch can still have a later exit. A point strictly inside is
    // needed for a numerical bracket; the interval proof is separate.
    if a <= 0. {
        l = 0.5;
        a = representative(form, phase, l);
    }
    if !(a > 0. && b < 0.) {
        return None;
    }
    for _ in 0..64 {
        let proposed = l + (r - l) * (a / (a - b));
        let x = if l < proposed && proposed < r {
            proposed
        } else {
            (l + r) * 0.5
        };
        if x == l || x == r {
            break;
        }
        let y = representative(form, phase, x);
        if y == 0. {
            return Some(x);
        }
        if y > 0. {
            (l, a) = (x, y);
        } else {
            (r, b) = (x, y);
        }
    }
    Some(if a < -b { l } else { r })
}

fn with_phase(
    ds: &[Device],
    n: usize,
    sample: Sample,
    origin: Option<&Root>,
    reduction: &Reduction,
    tones: &[Tone],
    phase: &[Q],
) -> Vec<Row> {
    let mut matrix = rows(ds, n, sample);
    if let Some(previous) = origin {
        previous.apply_history(ds, sample, &mut matrix);
    }
    let source = |d: &Device, quadrature: usize| match d.kind {
        Kind::Sine(amplitude, f) => tones
            .iter()
            .position(|tone| tone.f == f)
            .map_or_else(Q::zero, |j| q(amplitude) * &phase[2 * j + quadrature]),
        _ => Q::zero(),
    };
    for d in ds {
        if matches!(d.kind, Kind::Sine(..)) {
            matrix[d.branch()][n] = -source(d, 1);
        }
    }
    reduction.apply(
        ds,
        &mut matrix,
        |i| match ds[i].kind {
            Kind::Sine(_, f) => source(&ds[i], 2) * q(TAU * f),
            _ => Q::zero(),
        },
        -1.,
    );
    matrix
}

// RHS at each extreme of its true interval. The residual maximum occurs
// at an endpoint, while the denominator uses its minimum over the interval.
fn eta(low: &[Row], high: &[Row], values: &[f64]) -> Q {
    low.iter()
        .zip(high)
        .map(|(a, b)| {
            let n = values.len();
            let mut sum = Q::zero();
            let mut scale = Q::zero();
            for (c, &x) in a[..n].iter().zip(values) {
                let v = c * q(x);
                scale += v.abs();
                sum += v;
            }
            let l = &a[n];
            let r = &b[n];
            let rhs_min = if l.signum() == r.signum() {
                l.abs().min(r.abs())
            } else {
                Q::zero()
            };
            (&sum + l).abs().max((&sum + r).abs()) / (scale + rhs_min).max(Q::one())
        })
        .max()
        .unwrap_or_default()
}

struct Observation {
    simple: Option<bool>,
    interval: bool,
    reason: &'static str,
    elapsed_error_ps: Option<f64>,
    eta: Option<f64>,
    mode: Option<bool>,
}

impl Default for Observation {
    fn default() -> Self {
        Self {
            simple: None,
            interval: false,
            reason: "pencil",
            elapsed_error_ps: None,
            eta: None,
            mode: None,
        }
    }
}

fn replay(
    ds: &[Device],
    n: usize,
    start: f64,
    end: f64,
    origin: Option<&Root>,
    expected_exit: usize,
    exact: &Root,
    observation: &mut Observation,
) -> Option<()> {
    let mut work = Work::default();
    let length = q(end) - q(start);
    let mut trial = Trial::new(ds, start, origin, frequencies(ds))?;
    let model = Pencil::build(ds, n, &trial.tones, origin, &mut work)?;
    let reduction = Reduction::build(ds, n);
    let single = trial.tones.len() == 1 && !Reduction::sine_loop(ds, n);
    if single && model.det.first().is_some_and(Zero::is_zero) {
        let tone = &mut trial.tones[0];
        let f = tone.f;
        let d = ds
            .iter()
            .find(|d| matches!(d.kind, Kind::Sine(a,w) if w == f && a != 0.))?;
        let Kind::Sine(a, _) = d.kind else {
            unreachable!()
        };
        tone.origin = Some((
            q(crate::solver::sine_voltage(a, f, start)) / q(a),
            q(a * (TAU * start * f).cos()) / q(a),
        ));
    } else if single {
        // The single-tone exact path uses absolute phase in a regular mode.
        trial.tones[0].origin = None;
    }
    let margins: Vec<_> = ds
        .iter()
        .enumerate()
        .filter(|(_, d)| switch_sign(d).is_some())
        .map(|(i, d)| {
            let original = model.form(|r| margin(d, r));
            let mut normal = model.shape(&original).unwrap_or_else(|| original.clone());
            normalize(&mut normal, &length);
            let packed = pack(&normal);
            (i, original, normal, packed)
        })
        .collect();
    let phase = Phases::new(&trial, &length)?;
    let ref_h = (&exact.elapsed / &length).to_f64()?;
    let (_, _, ref_form, ref_packed) = margins.iter().find(|m| m.0 == expected_exit)?;
    // Classify the reference independently of the candidate's global proof.
    // Several proportional inequalities can describe a single simple zero.
    let local = interval(ref_h.next_down(), ref_h.next_up());
    let transverse = evaluate_jet(ref_packed, &phase, local).0[1].hi < 0.;
    let other_surface = margins.iter().any(|(i, _, form, _)| {
        *i != expected_exit
            && form != ref_form
            && form.iter().any(|p| !p.is_empty())
            && margin(&ds[*i], &exact.left).is_zero()
    });
    observation.simple = Some(transverse && !other_surface);

    observation.reason = "end-signs";
    let (exit, original, normal, trial_margin, x) = margins
        .iter()
        .filter_map(|(i, original, normal, packed)| {
            secant(packed, &phase).map(|x| (i, original, normal, packed, x))
        })
        .min_by(|a, b| a.4.total_cmp(&b.4))?;
    let tau = q(x) * &length;
    let h = float(&tau);
    let tau = q(h);
    observation.elapsed_error_ps = Some(float(&(&tau - &exact.elapsed)).abs() * 1e12);
    let radius = 0.12e-12 / float(&length);
    let (l, r) = (x - radius, x + radius);
    observation.reason = "bracket";
    if 0. < l
        && r < 1.
        && float(&length) * (r - l) <= 0.25e-12
        && evaluate_jet(trial_margin, &phase, Bound::raw(l)).0[0].lo > 0.
        && evaluate_jet(trial_margin, &phase, Bound::raw(r)).0[0].hi < 0.
    {
        observation.reason = "derivative";
        if evaluate_jet(trial_margin, &phase, interval(0., r)).0[1].hi < 0. {
            observation.reason = "other-margin";
            let zero = Q::zero();
            let others = margins.iter().all(|(_, _, form, packed)| {
                form == normal || form.iter().all(Vec::is_empty) || {
                    let start_sign = evaluate_jet(packed, &phase, Bound::raw(0.)).0[0].lo >= 0.
                        || trial.sign(form, &zero).is_some_and(|s| !s.is_lt());
                    covered(packed, &phase, r, start_sign)
                }
            });
            observation.reason = "denominator";
            let denominator = bounds(&model.det, &Q::zero(), &(&length * q(r)));
            observation.interval = others && denominator.0.is_positive();
            if !others {
                observation.reason = "other-margin";
            }
        }
    }

    let time = float(&(q(start) + &tau));
    let sample = Sample {
        h,
        ..Sample::step(time, start)
    };
    let domain = trial.box_at(&tau, &tau, 160);
    let mut coordinates: Vec<_> = domain.iter().map(midpoint).collect();
    let left = if trial.tones.is_empty() {
        let mut accepted = None;
        for d in ds.iter().filter(|d| winding(d)) {
            let mut matrix = with_phase(
                ds,
                n,
                sample,
                origin,
                &reduction,
                &trial.tones,
                &coordinates,
            );
            let row = &mut matrix[d.branch()];
            row.fill(Q::zero());
            let diode = &ds[*exit];
            if diode.conducting {
                row[diode.branch()] = Q::one();
            } else {
                if let Some(p) = diode.p {
                    row[p] += Q::one();
                }
                if let Some(m) = diode.n {
                    row[m] -= Q::one();
                }
            }
            if !departure::determinant(matrix.clone()).is_zero() {
                accepted = solve(matrix);
                break;
            }
        }
        accepted?
    } else {
        // In the reduced response this is row replacement in the augmented
        // system: remove one independent excitation equality and insert the
        // diode equality. Sine also drives the voltage source row, while
        // cosine can drive the differentiated KVL for dependent storage.
        let coefficients: Row = original.iter().map(|p| value(p, &tau)).collect();
        let pivot = (1..coefficients.len())
            .filter(|&i| !coefficients[i].is_zero())
            .max_by_key(|&i| coefficients[i].abs())?;
        coordinates[pivot] = -coefficients
            .iter()
            .zip(&coordinates)
            .enumerate()
            .filter(|(i, _)| *i != pivot)
            .map(|(_, (a, b))| a * b)
            .sum::<Q>()
            / &coefficients[pivot];
        let denom = value(&model.det, &tau);
        if denom.is_zero() {
            return None;
        }
        (0..n)
            .map(|i| {
                model
                    .form(|v| v[i].clone())
                    .iter()
                    .zip(&coordinates)
                    .map(|(p, c)| value(p, &tau) * c)
                    .sum::<Q>()
                    / &denom
            })
            .collect()
    };
    let values: Vec<_> = left.iter().map(float).collect();
    if !values.iter().all(|v| v.is_finite()) {
        return None;
    }
    let low: Row = domain.iter().map(|b| b.0.clone()).collect();
    let high: Row = domain.iter().map(|b| b.1.clone()).collect();
    // Take the exact RHS interval per row, even when dependent KVL has
    // signed contributions from more than one tone.
    let base = with_phase(
        ds,
        n,
        sample,
        origin,
        &reduction,
        &trial.tones,
        &vec![Q::zero(); low.len()],
    );
    let mut lower = base.clone();
    let mut upper = base.clone();
    for k in 1..low.len() {
        let mut unit = vec![Q::zero(); low.len()];
        unit[k] = Q::one();
        let delta = with_phase(ds, n, sample, origin, &reduction, &trial.tones, &unit);
        for i in 0..n {
            let c = &delta[i][n] - &base[i][n];
            let (l, r) = product((c.clone(), c), (low[k].clone(), high[k].clone()));
            lower[i][n] += l;
            upper[i][n] += r;
        }
    }
    observation.eta = Some(float(&eta(&lower, &upper, &values)));
    if observation.interval {
        observation.reason = "recovery";
    }
    if !margin(&ds[*exit], &left).is_zero() {
        return None;
    }
    let mut candidate = exact.clone();
    candidate.lo = time;
    candidate.hi = time;
    candidate.elapsed = tau;
    candidate.display_time = time;
    candidate.left = left;
    candidate.tones = trial
        .tones
        .iter()
        .zip(coordinates[1..].chunks_exact(2))
        .map(|(tone, pair)| (tone.f, pair[0].clone(), pair[1].clone()))
        .collect();
    candidate.phase = None;
    candidate.branches.clear();
    let mut mode = ds.to_vec();
    mode[*exit].conducting = !mode[*exit].conducting;
    let result = TrapezoidalInstant::default().restart(
        &mut mode,
        n,
        Sample::step(time, time),
        Some(&candidate),
        &mut Default::default(),
    );
    let changes: Vec<_> = mode
        .iter()
        .zip(ds)
        .enumerate()
        .filter_map(|(i, (a, b))| (a.conducting != b.conducting).then_some(i))
        .collect();
    observation.mode = Some(result.is_ok() && changes == exact.branches);
    if observation.interval {
        observation.reason = "measured";
    }
    Some(())
}

pub(in crate::solver) fn observe(
    ds: &[Device],
    n: usize,
    start: f64,
    end: f64,
    origin: Option<&Root>,
    exit: usize,
    root: &Root,
) {
    if !ENABLED.get() {
        return;
    }
    let mut o = Observation::default();
    replay(ds, n, start, end, origin, exit, root, &mut o);
    println!(
        "A,{:.17e},{},{},{:?},{},{},{:?},{:?},{:?},{}",
        root.display_time,
        ds[exit].id,
        if ds[exit].conducting { "off" } else { "on" },
        o.simple,
        o.interval,
        o.reason,
        o.elapsed_error_ps,
        o.eta,
        o.mode,
        root.branches.len()
    );
}
