use super::*;
use std::collections::BTreeMap;

/// The mode and the simulation's dyadic step ceiling determine the interval
/// matrix. Keep the resulting margin transfers and refill just their inputs.
pub(in crate::solver) struct DcSweep {
    horizon: f64,
    trapezoidal: bool,
    coefficients: Vec<usize>,
    current: Option<(Vec<u64>, Option<Margins>)>,
    modes: BTreeMap<Vec<u64>, Option<Margins>>,
}

struct Margins {
    stores: Vec<(usize, bool)>,
    input: Vec<Bound>,
    // Constant lower bound followed by nonzero storage/slope coefficients.
    forms: Vec<(f64, Vec<(usize, Bound)>)>,
}

impl DcSweep {
    pub(in crate::solver) fn new(ds: &[Device<'_>], step: f64, trapezoidal: bool) -> Self {
        // The next power of two covers differences of neighboring grid
        // times even when their rounded lengths differ from the grid step.
        let exponent = (step.to_bits() >> 52) + 1;
        Self {
            horizon: f64::from_bits(exponent << 52),
            trapezoidal,
            coefficients: ds
                .iter()
                .enumerate()
                .filter_map(|(i, d)| d.mode_coefficient().map(|_| i))
                .collect(),
            current: None,
            modes: BTreeMap::new(),
        }
    }

    pub(in crate::solver) fn keeps(
        &mut self,
        ds: &[Device<'_>],
        system: &mut System,
        sample: Sample,
        origin: Option<&Root>,
    ) -> bool {
        if !(sample.h > 0. && sample.h.next_up() <= self.horizon && self.horizon.is_finite()) {
            return false;
        }
        let coefficients = || {
            self.coefficients
                .iter()
                .map(|&i| ds[i].mode_coefficient().expect("fixed coefficient slot"))
        };
        if !self
            .current
            .as_ref()
            .is_some_and(|(key, _)| key.iter().copied().eq(coefficients()))
        {
            let key = coefficients().collect::<Vec<_>>();
            let form = if let Some(cached) = self.modes.remove(&key) {
                cached
            } else {
                let n = system.rhs.len();
                if ds.iter().any(|d| {
                    d.winding_history.is_some()
                        || d.storage()
                            .is_some_and(|s| s.slope.is_some() != self.trapezoidal)
                }) {
                    return false;
                }
                if n <= 32 && system.voltage_modes.get(ds, n, sample).is_none() {
                    Margins::build(
                        ds,
                        n,
                        self.horizon,
                        self.trapezoidal,
                        system.singletons.branches(ds, n),
                    )
                } else {
                    None
                }
            };
            if let Some((previous, cached)) = self.current.replace((key, form)) {
                if self.modes.len() >= 31 {
                    self.modes.clear();
                }
                self.modes.insert(previous, cached);
            }
        }
        self.current
            .as_mut()
            .unwrap()
            .1
            .as_mut()
            .is_some_and(|f| f.keeps(ds, origin, self.trapezoidal))
    }
}

impl Margins {
    fn build(
        ds: &[Device<'_>],
        n: usize,
        horizon: f64,
        trap: bool,
        cuts: &[usize],
    ) -> Option<Self> {
        let mut matrix = Equations(vec![vec![Bound::default(); n + 1]; n]);
        let sample = Sample::step(horizon, 0.);
        let step = Bound {
            value: horizon,
            lo: 0.,
            hi: horizon,
        } * Bound::raw(if trap { 0.5 } else { 1. });
        let mut stores = Vec::new();
        let mut rhs = Vec::new();
        for (i, d) in ds.iter().enumerate() {
            if matches!(d.kind, super::super::super::Kind::Sine(..)) {
                return None;
            }
            constitutive::assemble(&mut matrix, d, sample);
            if let Some(s) = d.storage() {
                let k = d.branch();
                let cut = s.variable == Variable::Current && cuts.contains(&k);
                let (state, slope) = sweep_storage(&mut matrix, d, s, step, cut);
                matrix.rhs(k, Bound::default());
                stores.push((i, cut));
                rhs.push((k, state));
                rhs.push((k, if trap { slope } else { Bound::default() }));
            }
        }
        for row in &mut matrix.0 {
            row.resize(n + 1 + rhs.len(), Bound::default());
        }
        for (j, (k, gain)) in rhs.into_iter().enumerate() {
            matrix.0[k][n + 1 + j] = gain;
        }
        if !matrix.0.iter().flatten().all(|b| b.finite()) {
            return None;
        }
        // Elimination shares one interval matrix across the constant RHS and
        // the unit RHS for every history coordinate. By linearity each
        // enclosed response describes its coefficient for every h <= H.
        forward::<true>(&mut matrix.0).ok()?;
        let responses = (n..matrix.0[0].len())
            .map(|j| substitute::<true>(&matrix.0, j))
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        let mut forms = Vec::new();
        for (d, sign) in ds.iter().filter_map(|d| switch_sign(d).map(|s| (d, s))) {
            let margin = |x: &[Bound]| {
                let b = if d.conducting {
                    x[d.branch()]
                } else {
                    -Bound::voltage(d, x)
                };
                if sign > 0. { b } else { -b }
            };
            let base = margin(&responses[0]);
            let terms: Vec<_> = responses[1..]
                .iter()
                .enumerate()
                .map(|(j, x)| (j, margin(x)))
                .filter(|(_, b)| !b.zero())
                .collect();
            if !base.finite() || terms.iter().any(|(_, b)| !b.finite()) {
                return None;
            }
            forms.push((base.lo, terms));
        }
        let input = vec![Bound::default(); 2 * stores.len()];
        Some(Self {
            stores,
            input,
            forms,
        })
    }

    fn keeps(&mut self, ds: &[Device<'_>], origin: Option<&Root>, trap: bool) -> bool {
        for (slots, &(i, cut)) in self.input.chunks_exact_mut(2).zip(&self.stores) {
            let d = &ds[i];
            let s = d.storage().unwrap();
            if d.winding_history.is_some() || s.slope.is_some() != trap {
                return false;
            }
            let state = if let Some(root) = origin {
                let Some(value) = root.storage(d) else {
                    return false;
                };
                if value.is_zero() {
                    Bound::default()
                } else {
                    let Some(rounded) = value.to_f64() else {
                        return false;
                    };
                    Bound::enclosing(rounded)
                }
            } else {
                Bound::raw(s.state)
            };
            let slope = Bound::raw(s.slope.unwrap_or(0.));
            if !state.finite() || !slope.finite() || (cut && !state.zero()) {
                return false;
            }
            slots[0] = state;
            slots[1] = slope;
        }
        self.forms.iter().all(|(base, form)| {
            let mut lower = *base;
            for &(j, c) in form {
                let x = self.input[j];
                // A bilinear term attains its minimum at a corner. FMA
                // rounds the product plus the running lower bound just
                // once. One step toward -infinity encloses that rounding,
                // including a subnormal result or cancellation to zero.
                lower = if x.lo == x.hi {
                    let a = if x.lo >= 0. { c.lo } else { c.hi };
                    a.mul_add(x.lo, lower)
                } else {
                    c.lo.mul_add(if c.lo >= 0. { x.lo } else { x.hi }, lower)
                        .min(c.hi.mul_add(if c.hi >= 0. { x.lo } else { x.hi }, lower))
                };
                if !lower.is_finite() {
                    return false;
                }
                lower = lower.next_down();
            }
            lower >= 0.
        })
    }
}
