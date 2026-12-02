//! Fixed-circuit continuous references. Voltages in the tank state are scaled
//! by 40 V to keep the exponential's row norm commensurate with the currents.
use super::coupled::Windings;
use super::{advance, crossing};
use std::f64::consts::TAU;

pub const BUS: f64 = 400.;
const VSCALE: f64 = 40.;
pub const HALF: f64 = 5e-6;
pub const DEAD: f64 = 200e-9;
pub const STOP: f64 = 4. * HALF;
const C: f64 = 0.4e-6;
const R: f64 = 0.6;
const COSS: f64 = 1e-9;
const TANK: Windings = Windings {
    l1: 100e-6 + 10e-6,
    l2: 100e-6 / (0.9 * 0.9) + 10e-6,
    mutual: 100e-6 / 0.9,
};
type State = [f64; 6];
type Matrix = [State; 6];

// [i1, i2, vc1/S, vc2/S, vab/S, Vbat/S]. Currents enter the dots; each
// capacitor uses the passive sign convention in series with its winding.
// The two conducting rectifier diodes impose Vrec = diagonal * Vbat.
fn tank_matrix(diagonal: f64, free: bool) -> Matrix {
    let mut a = [[0.; 6]; 6];
    let v1 = [-R, 0., -VSCALE, 0., VSCALE, 0.];
    let v2 = [0., -R, 0., -VSCALE, 0., diagonal * VSCALE];
    for col in 0..6 {
        [a[0][col], a[1][col]] = TANK.slopes([v1[col], v2[col]]);
    }
    a[2][0] = 1. / (C * VSCALE);
    a[3][1] = a[2][0];
    if free {
        // Each floating leg sees 2*Coss; the two legs move oppositely.
        a[4][0] = -1. / (COSS * VSCALE);
    }
    a
}

struct Segment {
    start: f64,
    end: f64,
    state: State,
    matrix: Matrix,
}

// Certify diode-current sign throughout a segment, including a zero-current
// endpoint. For y=x' with y'=Ay, the change of component y_j is bounded by
// ||A_j|| expm1(||A|| dt) ||y(0)|| / ||A||. A slope of fixed sign puts the
// minimum at an endpoint. Otherwise use its integrated absolute bound.
fn check_current(seg: &Segment, end: f64, j: usize, sign: f64) {
    let n = ((end - seg.start) / 20e-9).ceil().max(1.) as usize;
    let dt = (end - seg.start) / n as f64;
    let norm = seg
        .matrix
        .iter()
        .map(|row| row.iter().map(|a| a.abs()).sum::<f64>())
        .fold(0., f64::max);
    let row = seg.matrix[j].iter().map(|a| a.abs()).sum::<f64>();
    let mut x = seg.state;
    for _ in 0..n {
        let dx = seg
            .matrix
            .map(|a| a.iter().zip(x).map(|(a, b)| a * b).sum::<f64>());
        let change =
            row / norm * (norm * dt).exp_m1() * dx.iter().map(|s| s.abs()).fold(0., f64::max);
        let next = advance(&seg.matrix, x, dt);
        let lower = if dx[j].abs() > change {
            (sign * x[j]).min(sign * next[j])
        } else {
            sign * x[j] - dt * (dx[j].abs() + change)
        };
        assert!(lower >= -1e-11, "diode current sign not certified: {lower}");
        x = next;
    }
}
pub struct Settled {
    segments: Vec<Segment>,
    pub clamp_starts: Vec<f64>,
}

impl Settled {
    pub fn at(&self, time: f64) -> [f64; 3] {
        let index = self.segments.partition_point(|s| s.end < time);
        let seg = &self.segments[index];
        assert!(time >= seg.start);
        let x = advance(&seg.matrix, seg.state, time - seg.start);
        [x[0], x[1], x[4] * VSCALE]
    }
}

pub fn settled() -> Settled {
    // Periodic warm start from half-wave antisymmetry, independently solved
    // with DOP853 plus a four-variable shooting residual x(T/2) + x(0).
    let initial = [
        17.428330529811,
        -7.7303281266845,
        58.493183586271 / VSCALE,
        -54.819811031377 / VSCALE,
        BUS / VSCALE,
        BUS / VSCALE,
    ];
    let mut x = initial;
    let mut trace = Settled {
        segments: Vec::new(),
        clamp_starts: Vec::new(),
    };
    for half in 0..4 {
        let old = if half % 2 == 0 { 1. } else { -1. };
        let start = half as f64 * HALF;
        let end = (half + 1) as f64 * HALF;
        let gate = start + DEAD;
        let free = tank_matrix(old, true);
        let held = tank_matrix(old, false);
        let next = tank_matrix(-old, false);
        // This orbit has one rail contact followed by one rectifier reversal
        // per dead time. Bound each root with the actual physical margin.
        let contact = start + crossing(&free, x, DEAD / 2., |s| BUS / VSCALE + old * s[4]);
        trace.clamp_starts.push(contact);
        trace.segments.push(Segment {
            start,
            end: contact,
            state: x,
            matrix: free,
        });
        x = advance(&free, x, contact - start);
        assert!(-old * x[1] > 0.);
        x[4] = -old * BUS / VSCALE;
        let zero = contact + crossing(&held, x, gate - contact, |s| -old * s[1]);
        trace.segments.push(Segment {
            start: contact,
            end: zero,
            state: x,
            matrix: held,
        });
        x = advance(&held, x, zero - contact);
        x[1] = 0.;
        // With i2=0 the open secondary would already forward-bias the
        // opposite diagonal. Thus no finite open interval follows this root.
        let v1 = VSCALE * (x[4] - x[2]) - R * x[0];
        let open = TANK.mutual / TANK.l1 * v1 + VSCALE * x[3];
        assert!(-old * open > BUS);
        trace.segments.push(Segment {
            start: zero,
            end,
            state: x,
            matrix: next,
        });

        // No earlier rail return or rectifier reversal between the roots.
        let n = trace.segments.len();
        for (seg, secondary) in trace.segments[n - 3..].iter().zip([-old, -old, old]) {
            check_current(seg, seg.end, 1, secondary);
            check_current(seg, seg.end.min(gate), 0, old);
        }
        x = advance(&next, x, end - zero);
        // Every half-period returns the sign-reversed initial condition
        // (including both capacitor voltages); no transient is being scored.
        for j in 0..5 {
            assert!((x[j] + old * initial[j]).abs() < 2e-9);
        }
    }
    trace
}

// Integrate a linear current interpolant on one full switching period.
// The second input is signed current into the battery positive terminal.
pub fn metrics(rows: &[(f64, [f64; 2])]) -> [f64; 3] {
    let duration = rows.last().unwrap().0 - rows[0].0;
    let mut peak = 0_f64;
    let mut square = 0.;
    let mut charge = 0.;
    for pair in rows.windows(2) {
        let [(a, [i, k]), (b, [j, l])] = [pair[0], pair[1]];
        let dt = b - a;
        peak = peak.max(i.abs()).max(j.abs());
        square += dt * (i * i + i * j + j * j) / 3.;
        charge += dt * (k + l) / 2.;
    }
    [peak, (square / duration).sqrt(), BUS * charge / duration]
}

// Floating receiver with no common-mode constraint. In the open mode
// v2 = M/L1 * v1. At the first outward rail crossing v2 is clamped to ±400 V.
pub const FLOAT_STOP: f64 = 250e-6;
pub fn floating(polarity: f64, time: f64) -> (f64, f64, [f64; 4]) {
    let w = TAU * 1000.;
    let windings = Windings {
        l1: 1e-3,
        l2: 1e-3,
        mutual: 0.5e-3,
    };
    let input = polarity * 1000.;
    let voc = windings.mutual / windings.l1 * input;
    // [i1,i2,sin,cos,1]; generated from zero initial flux/current.
    let mut a = [[0.; 5]; 5];
    a[2][3] = w;
    a[3][2] = -w;
    a[0][2] = input / windings.l1;
    let initial = [0., 0., 0., 1., 1.];
    let root = crossing(&a, initial, FLOAT_STOP, |s| BUS - polarity * voc * s[2]);
    if time <= root {
        return (root, voc * (w * time).sin(), [0.; 4]);
    }
    let state = advance(&a, initial, root);
    [a[0][2], a[1][2]] = windings.slopes([input, 0.]);
    [a[0][4], a[1][4]] = windings.slopes([0., polarity * BUS]);
    let i2 = advance(&a, state, time - root)[1];
    let diodes = if polarity > 0. {
        [-i2, 0., 0., -i2]
    } else {
        [0., i2, i2, 0.]
    };
    (root, polarity * BUS, diodes)
}

// Open opposite winding. The 10 mH sending winding initially supplies 0.1 A
// into the lower-rail leg; its free current falls as the two Coss charge.
pub const MISSED_GATE: f64 = 100e-9;
pub fn missed_vds(time: f64) -> f64 {
    assert!((0. ..=MISSED_GATE).contains(&time));
    let l2 = 10e-3;
    let z = (l2 / 200e-12_f64).sqrt();
    let a = [[0., -z / l2], [1. / (200e-12 * z), 0.]];
    482. - z * advance(&a, [0.1, 0.], time)[1]
}
#[test]
fn settled_charge_has_zvs_at_every_gate_and_balance_over_one_period() {
    let trace = settled();
    for (half, &contact) in trace.clamp_starts.iter().enumerate() {
        let start = half as f64 * HALF;
        assert!((contact - start - 47.077630740e-9).abs() < 1e-12);
        let dir = if half % 2 == 0 { 1. } else { -1. };
        let [i1, _, vab] = trace.at(start + DEAD);
        assert!(dir * i1 > 0. && (vab + dir * BUS).abs() < 1e-9);
    }
    let mut source_work = 0.;
    let mut losses = 0.;
    let mut previous = trace.at(2. * HALF);
    let mut rows = vec![(2. * HALF, [previous[0], previous[1].abs()])];
    let n = 4096;
    for j in 1..=n {
        let t = STOP * (0.5 + 0.5 * j as f64 / n as f64);
        let [i, k, v] = trace.at(t);
        let dt = t - rows.last().unwrap().0;
        source_work += dt * (previous[2] * previous[0] + v * i) / 2.;
        losses += dt * R * (previous[0].powi(2) + previous[1].powi(2) + i * i + k * k) / 2.;
        rows.push((t, [i, k.abs()]));
        previous = [i, k, v];
    }
    let [peak, rms, power] = metrics(&rows);
    assert!((peak - 18.679286155).abs() < 1e-5);
    assert!((rms - 13.424739916).abs() < 1e-5);
    assert!((power - 3641.181494887).abs() < 0.01);
    assert!(((source_work - losses) / (2. * HALF) - power).abs() < 0.05);
}

#[test]
fn floating_receiver_blocks_until_either_rail_threshold() {
    let w = TAU * 1000.;
    let expected = 0.8_f64.asin() / w;
    for sign in [1., -1.] {
        let (root, _, diodes) = floating(sign, expected - 1e-9);
        assert!((root - expected).abs() < 1e-12);
        assert_eq!(diodes, [0.; 4]);
        let (_, v, d) = floating(sign, FLOAT_STOP);
        // Integrate -di2=(M vin-L1 vrect)/det from threshold to the crest.
        let charge_current = (0.5 * (w * root).cos() / w - 0.4 * (FLOAT_STOP - root)) / 0.75e-6;
        assert!(charge_current > 0.);
        let want = if sign > 0. {
            [charge_current, 0., 0., charge_current]
        } else {
            [0., charge_current, charge_current, 0.]
        };
        for (actual, exact) in d.into_iter().zip(want) {
            assert!((actual - exact).abs() < 1e-10);
        }
        assert_eq!(v, sign * BUS);
    }
}

#[test]
fn light_load_turn_on_lacks_the_charge_to_clamp() {
    let available = 0.1 * MISSED_GATE;
    let required = 200e-12 * 482.;
    assert!(available < required);
    let vds = missed_vds(MISSED_GATE);
    let exact = 482.
        - 0.1 * (10e-3 / 200e-12_f64).sqrt() * (MISSED_GATE / (10e-3 * 200e-12_f64).sqrt()).sin();
    assert!((vds - exact).abs() < 1e-11 && vds >= 482. - available / 200e-12);
    assert!(vds > 0.);
}
