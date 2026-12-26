//! Rank tests use only port incidence (including transformer ratios).
//! Never choose the rank from a resistance, capacitance or probe width.
use super::*;

#[derive(Clone, Debug, Default)]
struct Row {
    terms: Vec<(usize, f64)>,
    rhs: f64,
}

#[test]
fn residual_scales_with_both_sides_of_each_equation() {
    let row = Row {
        terms: vec![(0, 1.), (1, -1.)],
        rhs: 0.,
    };
    let check = |x: &[f64]| row.check(x, &mut 0., &mut 0.);
    assert!(check(&[1., 1. + 1.5e-8]).is_ok());
    assert!(check(&[0., 1e-9]).is_ok());
    assert_eq!(check(&[1., 1. + 3e-8]), Err(Failure::Residual));
    assert_eq!(check(&[0., 2e-9]), Err(Failure::Residual));
}

// Remove cancellation relative to the operands. A small turns ratio
// in isolation is still an independent coefficient.
fn subtract(x: f64, y: f64) -> f64 {
    let z = x - y;
    if z.abs() <= 64. * f64::EPSILON * x.abs().max(y.abs()) {
        0.
    } else {
        z
    }
}

impl Row {
    fn collect_terms(&mut self) {
        let mut sums = BTreeMap::new();
        for (k, a) in self.terms.drain(..) {
            let v = sums.entry(k).or_insert(0.);
            *v = subtract(*v, -a);
        }
        self.terms
            .extend(sums.into_iter().filter(|(_, a)| *a != 0.));
    }
    fn add(&mut self, index: Node, coefficient: f64) {
        if let Some(i) = index {
            self.terms.push((i, coefficient));
        }
    }
    fn combine(&mut self, other: &Self, scale: f64) {
        self.terms
            .extend(other.terms.iter().map(|&(i, a)| (i, scale * a)));
        self.rhs += scale * other.rhs;
    }
    fn value(&self, x: &[f64]) -> f64 {
        self.terms.iter().map(|&(i, a)| x[i] * a).sum::<f64>() - self.rhs
    }
    fn check(&self, x: &[f64], max: &mut f64, ratio: &mut f64) -> Result<(), Failure> {
        let error = self.value(x).abs();
        let scale = self.rhs.abs()
            + self
                .terms
                .iter()
                .map(|&(i, a)| (x[i] * a).abs())
                .sum::<f64>();
        if !error.is_finite() || !scale.is_finite() {
            return Err(Failure::NonFinite);
        }
        *max = max.max(error);
        *ratio = ratio.max(error / (1e-9_f64.max(1e-8 * scale)));
        if *ratio > 1. {
            return Err(Failure::Residual);
        }
        Ok(())
    }
}

// A transformer ratio is a binary fraction. Check pivots independently
// in a prime field, before rounding sums of coincident terminals. Since
// 2^31 = 1 modulo P, even negative binary exponents need only a shift.
// A nonzero minor here certifies independence over the input rationals.
// Zero alone is inconclusive: require the scaled real test to agree.
const P: u64 = (1 << 31) - 1;
fn residue(x: f64) -> u64 {
    let bits = x.to_bits();
    let exp = ((bits >> 52) & 2047) as i32;
    let significand = (bits & ((1 << 52) - 1)) | (u64::from(exp != 0) << 52);
    let shift = (exp.max(1) - 1023 - 52).rem_euclid(31);
    let value = ((significand % P) << shift) % P;
    if x < 0. && value != 0 {
        P - value
    } else {
        value
    }
}

// A basis row is a port with a unit pivot and the same linear
// combination of the original ports. A dependent port returns its loop.
struct Pivot {
    column: usize,
    row: Vec<f64>,
    check: Vec<u64>,
    combination: Row,
}

struct Basis {
    nodes: usize,
    transformer: bool,
    pivots: Vec<Pivot>,
}

impl Basis {
    fn new(nodes: usize, transformer: bool) -> Self {
        Self {
            nodes,
            transformer,
            pivots: vec![],
        }
    }

    fn insert(&mut self, port: &Row, branch: Node) -> Result<Option<Row>, Failure> {
        let mut v = vec![0.; self.nodes];
        let mut check = if self.transformer {
            vec![0; self.nodes]
        } else {
            vec![]
        };
        let mut scale = 0.;
        for &(i, a) in &port.terms {
            if self.transformer {
                check[i] = (check[i] + residue(a)) % P;
            }
            scale += a.abs();
            v[i] += a;
        }
        let mut combination = Row::default();
        combination.add(branch, 1.);
        for pivot in &self.pivots {
            // Cross multiplication avoids division. Both products and
            // their sum fit in u64 because P has only 31 bits.
            if self.transformer && check[pivot.column] != 0 {
                let b = check[pivot.column];
                let d = pivot.check[pivot.column];
                for (x, &y) in check.iter_mut().zip(&pivot.check) {
                    *x = (*x * d + (P - b) * y) % P;
                }
            }
            let a = v[pivot.column];
            if a == 0. {
                continue;
            }
            // Normalized pivot rows have infinity norm one.
            scale += a.abs();
            for (x, &y) in v.iter_mut().zip(&pivot.row) {
                *x -= a * y;
            }
            combination.combine(&pivot.combination, -a);
        }
        // A small leading coefficient can amplify subtraction noise by
        // the turns ratio. Normalize by the largest remaining coefficient.
        let Some(column) = (0..self.nodes).max_by(|&i, &j| v[i].abs().total_cmp(&v[j].abs()))
        else {
            return Ok(Some(combination));
        };
        let a = v[column];
        if !scale.is_finite() || !a.is_finite() {
            return Err(Failure::NonFinite);
        }
        if a.abs() <= 1e-12 * scale {
            if check.iter().any(|&x| x != 0) {
                return Err(Failure::UncertainRank);
            }
            return Ok(Some(combination));
        }
        if self.transformer && check[column] == 0 {
            return Err(Failure::UncertainRank);
        }
        for x in &mut v {
            *x /= a;
        }
        for (_, x) in &mut combination.terms {
            *x /= a;
        }
        self.pivots.push(Pivot {
            column,
            row: v,
            check,
            combination,
        });
        Ok(None)
    }

    // Elimination order need not match node order. Each pivot is still
    // zero in v when visited, and its coefficient in its own row is one.
    fn cut(&self, free: usize) -> Vec<f64> {
        let mut v = vec![0.; self.nodes];
        v[free] = 1.;
        for pivot in self.pivots.iter().rev() {
            v[pivot.column] = -pivot.row.iter().zip(&v).map(|(a, b)| a * b).sum::<f64>();
        }
        v
    }
}
#[derive(Debug)]
pub(in super::super) struct System {
    nodes: usize,
    original: Vec<Row>,
    rate: Vec<Row>,
    replacements: Vec<(usize, Row)>,
    gauges: Vec<usize>,
    held_current: Vec<usize>,
    sources: Vec<usize>,
}

impl System {
    pub(super) fn new(
        devices: &[Device],
        size: usize,
        gauges: &[usize],
        commands: &[(usize, Command)],
    ) -> Result<Self, Failure> {
        let nodes = devices
            .iter()
            .filter_map(|d| d.branch)
            .min()
            .unwrap_or(size);
        let transformer = devices.iter().any(|d| d.transformer().is_some());
        let mut voltage = Basis::new(nodes, transformer);
        let mut connected = Basis::new(nodes, transformer);
        let mut system = Self {
            nodes,
            original: vec![Row::default(); size],
            rate: vec![Row::default(); size],
            replacements: vec![],
            gauges: gauges.to_vec(),
            held_current: vec![],
            sources: commands.iter().map(|(k, _)| *k).collect(),
        };
        for &i in gauges {
            let mut gauge = Row::default();
            gauge.add(Some(i), 1.);
            connected.insert(&gauge, None)?;
        }
        let mut ideal = vec![];
        for d in devices {
            if matches!(d.kind, Kind::Voltmeter) {
                continue;
            }
            let mut port = Row::default();
            port.add(d.p, 1.);
            port.add(d.n, -1.);
            if let Some((p, n, ratio)) = d.transformer() {
                port.add(p, -ratio);
                port.add(n, ratio);
                // The combined port substitutes is = -n ip into KCL.
                // Recover the second current in its original MNA slot.
                let k = d.branch();
                system.original[k + 1].add(Some(k + 1), 1.);
                system.original[k + 1].add(Some(k), ratio);
            }
            if let Kind::Resistance { ohms, .. } = d.kind {
                for &(i, a) in &port.terms {
                    system.original[i].combine(&port, a / ohms);
                }
                connected.insert(&port, None)?;
                continue;
            }
            // The test-only system requires a branch equation for each
            // imposed current. DC injections have only a nodal RHS.
            if matches!(d.kind, Kind::DcCurrent(_)) {
                return Err(Failure::UnsupportedCommand);
            }
            let k = d.branch();
            for &(i, a) in &port.terms {
                system.original[i].add(Some(k), a);
            }
            let mut row = port.clone();
            let mut resistance = d.series_resistance;
            let mut current = false;
            let rate = &mut system.rate[k];
            match d.kind {
                Kind::Storage(s) => {
                    current = s.variable == Variable::Current;
                    row.rhs = s.state;
                    if current {
                        rate.combine(&port, 1. / s.scale);
                        rate.add(Some(k), -resistance / s.scale);
                    } else {
                        rate.add(Some(k), 1. / s.scale);
                    }
                }
                Kind::Dc(_) | Kind::Sine(..) | Kind::SignalSource { .. } => {
                    let cmd = commands
                        .iter()
                        .find(|(i, _)| *i == k)
                        .ok_or(Failure::UnsupportedCommand)?
                        .1;
                    row.rhs = cmd.value;
                    rate.rhs = -cmd.slope;
                    current = matches!(d.kind, Kind::SignalSource { voltage: false, .. });
                    if matches!(d.kind, Kind::SignalSource { .. }) {
                        resistance = 0.;
                    }
                }
                Kind::Nmos(_) | Kind::TimedSwitch(_) | Kind::Diode(_) => {
                    if d.is_open_switch() {
                        resistance = SWITCH_OFF_OHMS;
                    } else {
                        if resistance == 0. {
                            resistance = SWITCH_ON_OHMS;
                        }
                        if let Kind::Diode(vf) = d.kind {
                            row.rhs = vf;
                        }
                    }
                }
                Kind::IdealTransformer { .. } | Kind::Ammeter => {}
                Kind::DcCurrent(_) | Kind::Resistance { .. } | Kind::Voltmeter => unreachable!(),
            }
            if current {
                row.terms.clear();
                row.add(Some(k), 1.);
                system.held_current.push(k);
            } else {
                connected.insert(&port, None)?;
                if resistance != 0. {
                    row.add(Some(k), -resistance);
                } else {
                    ideal.push(k);
                }
            }
            system.original[k] = row;
        }
        // Keep independent source equations (especially a DC clamp) in
        // the factored matrix. Recovering a zero source rate as the sum
        // of large capacitor rates loses precision.
        // Eliminate ordinary two-terminal ports before a combined
        // transformer port. In a winding loop this keeps both capacitor
        // incidences exact and differentiates the turns relation last.
        ideal.sort_by_key(|k| {
            (
                system.original[*k].terms.len() > 2,
                !system.rate[*k].terms.is_empty(),
            )
        });
        let mut failures = vec![];
        for &k in &ideal {
            if let Some(combination) = voltage.insert(&system.original[k], Some(k))?
                && let Err(f) = system.replace(k, combination)
            {
                failures.push(f);
            }
        }
        // When source and storage disagree, distinguish intrinsic storage
        // conflicts by also testing the network without imposed voltages.
        if failures.contains(&Failure::ForcedVoltageJump) {
            let mut stored = Basis::new(nodes, transformer);
            for k in ideal {
                if !system.sources.contains(&k)
                    && let Some(row) = stored.insert(&system.original[k], Some(k))?
                    && let Err(f) = system.constraint(false, row)
                {
                    failures.push(f);
                }
            }
        }
        for i in 0..nodes {
            if connected.pivots.iter().any(|p| p.column == i) {
                continue;
            }
            let cut = connected.cut(i);
            let mut combination = Row::default();
            for (j, a) in cut.into_iter().enumerate() {
                if a == 0. {
                    continue;
                }
                for &(k, b) in &system.original[j].terms {
                    if system.held_current.contains(&k) {
                        combination.add(Some(k), a * b);
                    }
                }
            }
            if let Err(f) = system.replace(i, combination) {
                failures.push(f);
            }
        }
        if let Some(&failure) = failures.iter().min_by_key(|f| match f {
            Failure::VoltageConflict => 0,
            Failure::CurrentConflict => 1,
            Failure::ForcedVoltageJump => 2,
            Failure::ForcedCurrentJump => 3,
            Failure::CirculatingCurrent => 4,
            Failure::FloatingVoltage => 5,
            _ => 6,
        }) {
            return Err(failure);
        }
        Ok(system)
    }

    // Differentiate the dependent voltage sum or current balance once.
    // Retain its original equation for an independent check after solving.
    fn replace(&mut self, index: usize, combination: Row) -> Result<(), Failure> {
        let derivative = self.constraint(index < self.nodes, combination)?;
        self.replacements.push((index, derivative));
        Ok(())
    }
    fn constraint(&self, cut: bool, mut combination: Row) -> Result<Row, Failure> {
        let mut sum = 0.;
        let mut magnitude = 0.;
        let mut derivative = Row::default();
        let mut source = false;
        combination.collect_terms();
        for (k, a) in combination.terms {
            source |= self.sources.contains(&k);
            let term = a * self.original[k].rhs;
            sum += term;
            magnitude += term.abs();
            derivative.combine(&self.rate[k], a);
        }
        derivative.collect_terms();
        if sum.abs() > 1e-9_f64.max(magnitude * 1e-8) {
            if source && !derivative.terms.is_empty() {
                return Err(if cut {
                    Failure::ForcedCurrentJump
                } else {
                    Failure::ForcedVoltageJump
                });
            }
            return Err(if cut {
                Failure::CurrentConflict
            } else {
                Failure::VoltageConflict
            });
        }
        if derivative.terms.is_empty() {
            if derivative.rhs != 0. {
                return Err(if cut {
                    Failure::CurrentConflict
                } else {
                    Failure::VoltageConflict
                });
            }
            return Err(if cut {
                Failure::FloatingVoltage
            } else {
                Failure::CirculatingCurrent
            });
        }
        Ok(derivative)
    }

    // One iterative refinement with the same factors. At extreme turns
    // ratios the triangular solve can lose the smaller winding current
    // or leave a nonzero tangent on a DC clamp. Keep all residual checks.
    fn refine(
        &self,
        factors: &factor::Factors,
        rhs: &mut [f64],
        solution: &mut [f64],
    ) -> Result<(), Failure> {
        for (i, row) in self.original.iter().enumerate() {
            let row = self
                .replacements
                .iter()
                .find(|(k, _)| *k == i)
                .map_or(row, |(_, r)| r);
            for &(j, a) in &row.terms {
                rhs[i] -= a * solution[j];
            }
        }
        for &i in &self.gauges {
            rhs[i] = -solution[i];
        }
        let mut delta = vec![0.; solution.len()];
        if !factors.apply(rhs, &mut delta) {
            return Err(Failure::NonFinite);
        }
        for (dx, d) in solution.iter_mut().zip(delta) {
            *dx += d;
        }
        Ok(())
    }

    pub(super) fn solve(self, modes: Vec<(bool, bool)>) -> Result<Solution, Failure> {
        let n = self.original.len();
        let mut a = factor::MatrixBuffer::new(n);
        let mut rhs = vec![0.; n];
        let mut cuts = 0;
        for (i, row) in self.original.iter().enumerate() {
            let row =
                if let Some((_, replacement)) = self.replacements.iter().find(|(k, _)| *k == i) {
                    cuts += usize::from(i < self.nodes);
                    replacement
                } else {
                    row
                };
            for &(j, v) in &row.terms {
                a.add(i, j, v);
            }
            rhs[i] = row.rhs;
        }
        for &i in &self.gauges {
            a.set_gauge(i);
        }
        let mut factors = factor::Factors::default();
        factors.build(&mut a).map_err(|_| Failure::Singular)?;
        let mut x = vec![0.; n];
        if !factors.apply(&rhs, &mut x) {
            return Err(Failure::NonFinite);
        }
        self.refine(&factors, &mut rhs, &mut x)?;
        let mut s = Solution {
            x,
            slope: vec![0.; n],
            modes,
            kcl: 0.,
            kvl: 0.,
            differentiated: 0.,
            ratio: 0.,
            cuts,
            loops: self.replacements.len() - cuts,
            equations: self,
        };
        let system = &s.equations;
        for (i, row) in system.original.iter().enumerate() {
            let peak = if i < system.nodes || system.held_current.contains(&i) {
                &mut s.kcl
            } else {
                &mut s.kvl
            };
            row.check(&s.x, peak, &mut s.ratio)?;
            rhs[i] = system.rate[i].value(&s.x);
        }
        for (i, row) in &system.replacements {
            row.check(&s.x, &mut s.differentiated, &mut s.ratio)?;
            // The homogeneous choice for the free derivatives can change
            // loop currents and cut potentials, never a finite switch port.
            rhs[*i] = 0.;
        }
        if !factors.apply(&rhs, &mut s.slope) {
            return Err(Failure::NonFinite);
        }
        system.refine(&factors, &mut rhs, &mut s.slope)?;
        Ok(s)
    }
    // Evaluate the original storage/source rate before loop elimination.
    pub(in super::super) fn branch_rate(&self, branch: usize, x: &[f64]) -> f64 {
        self.rate[branch].value(x)
    }

    pub(in super::super) fn check_slope(&self, x: &[f64], slope: &[f64]) -> Result<(), Failure> {
        // Validate the tangent against the system actually factored.
        // Gauge rows constrain potential, not a redundant current balance.
        // Original KCL/KVL and the compatibility conditions on x were
        // checked above before replacing those rows for the tangent.
        for (i, row) in self.original.iter().enumerate() {
            if self.gauges.contains(&i) {
                if !slope[i].is_finite() {
                    return Err(Failure::NonFinite);
                }
                if slope[i].abs() > 1e-9 {
                    return Err(Failure::Residual);
                }
                continue;
            }
            let replacement = self.replacements.iter().find(|(k, _)| *k == i);
            let (terms, mut error, mut scale) = if let Some((_, r)) = replacement {
                (&r.terms, 0., 0.)
            } else {
                let rate = &self.rate[i];
                let scale = rate.rhs.abs()
                    + rate
                        .terms
                        .iter()
                        .map(|&(j, a)| (a * x[j]).abs())
                        .sum::<f64>();
                (&row.terms, rate.value(x), scale)
            };
            for &(j, a) in terms {
                let term = a * slope[j];
                error -= term;
                scale += term.abs();
            }
            if !error.is_finite() || !scale.is_finite() {
                return Err(Failure::NonFinite);
            }
            if error.abs() > 1e-9_f64.max(1e-8 * scale) {
                return Err(Failure::Residual);
            }
        }
        Ok(())
    }
}

#[test]
fn near_coincident_windings_do_not_silently_become_a_loop() {
    let port = |r: f64| Row {
        terms: vec![(0, 1.), (1, -r)],
        rhs: 0.,
    };
    let mut b = Basis::new(2, true);
    assert!(b.insert(&port(1.), Some(2)).unwrap().is_none());
    assert!(b.insert(&port(1.), Some(3)).unwrap().is_some());
    assert!(matches!(
        b.insert(&port(1_f64.next_up()), Some(3)),
        Err(Failure::UncertainRank)
    ));
}

#[test]
fn cut_back_substitution_follows_pivots_instead_of_node_numbers() {
    let mut b = Basis::new(3, true);
    for terms in [vec![(0, 1.), (2, -200.)], vec![(1, 1.), (2, -0.005)]] {
        assert!(b.insert(&Row { terms, rhs: 0. }, None).unwrap().is_none());
    }
    let x = b.cut(0);
    assert_eq!(x[0], 1.);
    assert!((x[0] - 200. * x[2]).abs() < 1e-14);
    assert!((x[1] - 0.005 * x[2]).abs() < 1e-14);

    // Pivot 2 needs the value of pivot 1. Descending node order
    // would evaluate it too early, leaving x[2] at zero.
    let mut coupled = Basis::new(3, true);
    for terms in [vec![(1, 1.), (2, -200.)], vec![(1, 1.), (0, -1.)]] {
        assert!(
            coupled
                .insert(&Row { terms, rhs: 0. }, None)
                .unwrap()
                .is_none()
        );
    }
    let x = coupled.cut(0);
    assert_eq!(x[0], 1.);
    assert!((x[1] - x[0]).abs() < 1e-14);
    assert!((x[1] - 200. * x[2]).abs() < 1e-14);
}
