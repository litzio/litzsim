//! Two finite-leakage windings. Currents enter the voltage-positive terminals.
use super::{Matrix, State, advance, crossing};

#[derive(Clone, Copy)]
pub struct Windings {
    pub l1: f64,
    pub l2: f64,
    pub mutual: f64,
}

impl Windings {
    pub fn slopes(self, [v1, v2]: [f64; 2]) -> [f64; 2] {
        let det = self.l1 * self.l2 - self.mutual.powi(2);
        assert!(self.l1 > 0. && self.l2 > 0. && det > 0.);
        [
            (self.l2 * v1 - self.mutual * v2) / det,
            (self.l1 * v2 - self.mutual * v1) / det,
        ]
    }

    fn flux(self, [i1, i2]: [f64; 2]) -> [f64; 2] {
        [
            self.l1 * i1 + self.mutual * i2,
            self.mutual * i1 + self.l2 * i2,
        ]
    }

    pub fn energy(self, i: [f64; 2]) -> f64 {
        let lambda = self.flux(i);
        (lambda[0] * i[0] + lambda[1] * i[1]) / 2.
    }
}

pub const PAIR: Windings = Windings {
    l1: 1e-3,
    l2: 1e-3,
    mutual: 0.5e-3,
};
pub const CAP: f64 = 1e-3;
// Four slow periods, 8π sqrt(C (L + |M|)).
pub const LC_END: f64 = 0.03078119592388474;

pub fn lc_matrix(mutual: f64) -> Matrix {
    let pair = Windings { mutual, ..PAIR };
    let mut a = [[0.; 5]; 5];
    for (col, voltage) in [[1., 0.], [0., 1.]].into_iter().enumerate() {
        let slope = pair.slopes(voltage);
        a[0][2 + col] = slope[0];
        a[1][2 + col] = slope[1];
    }
    a[2][0] = -1. / CAP;
    a[3][1] = -1. / CAP;
    a
}

pub fn lc_at(mutual: f64, t: f64) -> [f64; 4] {
    let [i1, i2, v1, v2, _] = advance(&lc_matrix(mutual), [0., 0., 1., 0., 1.], t);
    [i1, i2, v1, v2]
}

// With no return path, i2 and its right derivative must both be zero.
// A finite voltage cannot supply the impulse needed to remove nonzero i2.
fn open_voltages(i2: f64, primary: f64) -> Option<[f64; 2]> {
    (i2 == 0.).then(|| [primary, PAIR.mutual * primary / PAIR.l1])
}

fn constant_voltage(v: [f64; 2]) -> Matrix {
    let [d1, d2] = PAIR.slopes(v);
    let mut a = [[0.; 5]; 5];
    a[0][4] = d1;
    a[1][4] = d2;
    a
}

fn winding_row(x: State, v: [f64; 2]) -> [f64; 4] {
    [x[0], x[1], v[0], v[1]]
}

pub fn open_at(t: f64) -> [f64; 4] {
    let v = open_voltages(0., 12.).unwrap();
    winding_row(advance(&constant_voltage(v), [0.2, 0., 0., 0., 1.], t), v)
}

pub fn series_at(t: f64, sign: f64) -> [f64; 4] {
    // KCL fixes i2 = sign*i1. For unit di1/dt the port voltages are L (1,sign).
    let unit_v = PAIR.flux([1., sign]);
    let slope = 12. / (unit_v[0] + sign * unit_v[1]);
    let v = unit_v.map(|l| l * slope);
    winding_row(
        advance(&constant_voltage(v), [0.2, sign * 0.2, 0., 0., 1.], t),
        v,
    )
}

// The secondary is initially shorted through a commanded switch. Removing the
// switch at 50 µs either leaves no return or routes -i2 to the 3 V rail.
pub const OPEN_EDGE: f64 = 50e-6;
pub fn switched_cut_at(t: f64, right: bool, clamp: bool) -> Option<[f64; 4]> {
    let before = [12., 0.];
    let x = advance(
        &constant_voltage(before),
        [0., -0.2, 0., 0., 1.],
        t.min(OPEN_EDGE),
    );
    if t < OPEN_EDGE || (t == OPEN_EDGE && !right) {
        return Some(winding_row(x, before));
    }
    // With i2 < 0 the rectifier p2 -> +3 V has positive forward current.
    let after = if clamp && x[1] < 0. {
        [12., 3.]
    } else {
        open_voltages(x[1], 12.)?
    };
    Some(winding_row(
        advance(&constant_voltage(after), x, t - OPEN_EDGE),
        after,
    ))
}

pub struct Forward {
    peak_state: State,
    open_state: State,
    restart_state: State,
    pub extinction: f64,
}

impl Forward {
    pub fn new() -> Self {
        let peak_state = advance(&constant_voltage([12., 3.]), [0., 0., 0., 0., 1.], 100e-6);
        let decay = constant_voltage([-12., 3.]);
        let after_fall = crossing(&decay, peak_state, 100e-6, |x| -x[1]);
        let extinction = 100e-6 + after_fall;
        let mut open_state = advance(&decay, peak_state, after_fall);
        // At the bracketed zero of diode current the cut KCL imposes i2=0.
        open_state[1] = 0.;
        let open = open_voltages(open_state[1], -12.).unwrap();
        let restart_state = advance(&constant_voltage(open), open_state, 200e-6 - extinction);
        Self {
            peak_state,
            open_state,
            restart_state,
            extinction,
        }
    }

    pub fn at(&self, t: f64, right: bool) -> [f64; 4] {
        let before = |edge| t < edge || (t == edge && !right);
        let (start, x, v) = if before(100e-6) {
            (0., [0., 0., 0., 0., 1.], [12., 3.])
        } else if before(self.extinction) {
            (100e-6, self.peak_state, [-12., 3.])
        } else if before(200e-6) {
            (
                self.extinction,
                self.open_state,
                open_voltages(0., -12.).unwrap(),
            )
        } else {
            (200e-6, self.restart_state, [12., 3.])
        };
        winding_row(advance(&constant_voltage(v), x, t - start), v)
    }
}

fn near(value: f64, target: f64, tol: f64) {
    assert!(
        (value - target).abs() <= tol,
        "{value} vs {target}, tolerance {tol}"
    );
}

#[test]
fn coupled_lc_modes_phase_amplitude_energy_and_dots_over_four_periods() {
    let initial_energy = CAP / 2.;
    for k in 0..=256 {
        let t = LC_END * k as f64 / 256.;
        let [i1, i2, v1, v2] = lc_at(PAIR.mutual, t);
        for sign in [1., -1.] {
            let w = (CAP * (PAIR.l1 + sign * PAIR.mutual)).sqrt().recip();
            near(v1 + sign * v2, (w * t).cos(), 2e-12);
            near(i1 + sign * i2, CAP * w * (w * t).sin(), 2e-12);
        }
        let energy = PAIR.energy([i1, i2]) + CAP * (v1 * v1 + v2 * v2) / 2.;
        near(energy / initial_energy, 1., 1e-10);
        for (actual, expected) in lc_at(-PAIR.mutual, t).into_iter().zip([i1, -i2, v1, -v2]) {
            near(actual, expected, 2e-12);
        }
        let uncoupled = lc_at(0., t);
        assert_eq!([uncoupled[1], uncoupled[3]], [0.; 2]);
    }
}

#[test]
fn coupled_cuts_distinguish_an_open_secondary_a_series_pair_and_a_clamp() {
    for t in [0., 50e-6, 100e-6] {
        let [i1, i2, v1, v2] = open_at(t);
        near(i1, 0.2 + 12e3 * t, 2e-13);
        assert_eq!([i2, v1, v2], [0., 12., 6.]);
        for (sign, equivalent) in [(1., 3e-3), (-1., 1e-3)] {
            let [i1, i2, v1, v2] = series_at(t, sign);
            near(i1, 0.2 + 12. * t / equivalent, 2e-13);
            near(i2, sign * i1, 2e-13);
            near(v1 + sign * v2, 12., 2e-13);
        }
    }
    let before = switched_cut_at(OPEN_EDGE, false, false).unwrap();
    near(before[0], 0.8, 2e-13);
    near(before[1], -0.6, 2e-13);
    assert!(switched_cut_at(OPEN_EDGE, true, false).is_none());
    let after = switched_cut_at(OPEN_EDGE, true, true).unwrap();
    assert_eq!(&before[..2], &after[..2]);
    assert_eq!([before[3], after[3]], [0., 3.]);
    let end = switched_cut_at(100e-6, true, true).unwrap();
    near(end[0], 1.5, 2e-13);
    near(end[1], -0.8, 2e-13);
}

#[test]
fn forward_extinction_restarts_with_both_winding_currents_continuous() {
    let run = Forward::new();
    near(run.extinction, 400e-6 / 3., 1e-15);
    for (edge, i1, i2, v2_left, v2_right) in [
        (100e-6, 1.4, -0.4, 3., 3.),
        (run.extinction, 0.8, 0., 3., -6.),
        (200e-6, 0., 0., -6., 3.),
    ] {
        for (right, expected_v2) in [(false, v2_left), (true, v2_right)] {
            let actual = run.at(edge, right);
            near(actual[0], i1, 2e-13);
            near(actual[1], i2, 2e-13);
            near(actual[3], expected_v2, 2e-13);
        }
    }
    assert_eq!(run.at(180e-6, true)[1], 0.);
    near(-run.at(250e-6, true)[1], 0.2, 2e-13);
}
