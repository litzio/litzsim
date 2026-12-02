use super::{Matrix, State, advance, crossing};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Case {
    BuckCcm,
    BuckDcm,
    Boost,
    Half,
    Bridge,
    Pfc,
    LineDcm,
    LineMixed,
}
use Case::*;

pub struct Point {
    pub l: f64,
    pub c: f64,
    pub r: f64,
    pub esr: f64,
    pub series: f64,
    pub supply: f64,
    pub current: f64,
    pub voltage: f64,
    pub period: f64,
    pub cycles: usize,
    pub step: f64,
}
impl Case {
    pub fn point(self) -> Point {
        let buck = Point {
            l: 1e-3,
            c: 1e-6,
            r: 1000.,
            esr: 1e-6,
            series: 0.,
            supply: 5.,
            current: 0.,
            voltage: 4.8,
            period: 100e-6,
            cycles: 1,
            step: 1e-7,
        };
        match self {
            BuckDcm => buck,
            BuckCcm => Point {
                r: 15.,
                current: 0.12,
                voltage: 2.5,
                ..buck
            },
            Boost => Point {
                voltage: 15.,
                c: 100e-6,
                esr: 0.,
                r: 200.,
                ..buck
            },
            Half | Bridge => Point {
                l: 1e-3,
                c: 470e-6,
                r: 100.,
                esr: 0.,
                series: 4.,
                supply: 32.5,
                current: 0.,
                voltage: 10.,
                period: 0.02,
                cycles: 1,
                step: 10e-6,
            },
            LineDcm | LineMixed => Point {
                l: 4e-3,
                c: 470e-6,
                r: if self == LineDcm { 1800. } else { 300. },
                // Half-line periodic shooting at i(0)=0 and v(10 ms)=v(0).
                voltage: if self == LineDcm {
                    528.901471539995
                } else {
                    320.100020781664
                },
                current: 0.,
                supply: 120. * 2_f64.sqrt(),
                period: 1. / 4000.,
                cycles: 80,
                step: 1.25e-6,
                esr: 0.,
                series: 0.,
            },
            Pfc => Point {
                period: 0.0005,
                cycles: 40,
                supply: 10.,
                voltage: 50.,
                c: 470e-6,
                r: 500.,
                esr: 0.,
                step: 1e-6,
                ..buck
            },
        }
    }
    pub fn buck(self) -> bool {
        matches!(self, BuckCcm | BuckDcm)
    }
    pub fn rectifier(self) -> bool {
        matches!(self, Half | Bridge)
    }
    pub fn ac(self) -> bool {
        self.rectifier() || matches!(self, Pfc | LineDcm | LineMixed)
    }
}

// State [iL, vC (internal), sin(wt), cos(wt), 1]. At zero current the
// rectifier blocks until the applied voltage exceeds the capacitor voltage.
fn matrix(case: Case, p: &Point, gate: bool, conducting: bool, sign: f64) -> Matrix {
    let mut a = [[0.; 5]; 5];
    a[2][3] = TAU * 50.;
    a[3][2] = -TAU * 50.;
    let feeds_output = conducting && (case.buck() || case.rectifier() || !gate);
    let k = p.r / (p.r + p.esr);
    a[1][1] = -1. / ((p.r + p.esr) * p.c);
    if feeds_output {
        a[1][0] = k / p.c;
    }
    if conducting {
        a[0][0] = -p.series / p.l;
        if feeds_output {
            a[0][1] = -k / p.l;
            a[0][0] -= p.esr * k / p.l;
        }
        if case.ac() {
            a[0][2] = sign * p.supply / p.l;
        } else if !case.buck() || gate {
            a[0][4] = p.supply / p.l;
        }
    }
    a
}

#[derive(Default)]
pub struct Trace {
    pub samples: Vec<[f64; 3]>,
    pub events: Vec<f64>,
}

fn sample(p: &Point, t: f64, x: State, feeds: bool) -> [f64; 3] {
    let output = p.r / (p.r + p.esr) * (x[1] + if feeds { p.esr * x[0] } else { 0. });
    [t, x[0], output]
}

struct Segment<'a> {
    start: f64,
    end: f64,
    initial: State,
    matrix: &'a Matrix,
    feeds: bool,
}

pub fn simulate(case: Case, n: usize) -> Trace {
    walk(case, n, |_| {})
}

const FINE: usize = 4096;

fn walk(case: Case, n: usize, mut visit: impl FnMut(Segment)) -> Trace {
    assert!(n > 0 && n % 2 == 0); // Both PWM edges fall on observation boundaries.
    let p = case.point();
    let mut x = [p.current, p.voltage, 0., 1., 1.];
    let mut trace = Trace::default();
    let mut conducting = !case.rectifier();
    trace.samples.push(sample(&p, 0., x, case.buck()));
    for j in 0..n * p.cycles {
        let start = p.period * (j as f64 / n as f64);
        let end = p.period * ((j + 1) as f64 / n as f64);
        let gate = !case.rectifier() && j % n < n / 2;
        let sign = if case != Half && (TAU * 50. * (start + end) * 0.5).sin() < 0. {
            -1.
        } else {
            1.
        };
        if gate {
            conducting = true;
        }
        let mut a = matrix(case, &p, gate, conducting, sign);
        let mut segment_start = start;
        let h = end - start;
        let mut next = advance(&a, x, h);
        let feeds = case.buck() || case.rectifier() || !gate;
        let margin = |s: State| {
            if conducting {
                s[0]
            } else {
                s[1] - sign * p.supply * s[2]
            }
        };
        if !gate && (conducting || case.rectifier()) && margin(next) < 0. {
            let delta = crossing(&a, x, h, margin);
            segment_start = start + delta;
            visit(Segment {
                start,
                end: segment_start,
                initial: x,
                matrix: &a,
                feeds: feeds && conducting,
            });
            x = advance(&a, x, delta);
            if conducting {
                trace.events.push(start + delta);
            }
            x[0] = 0.;
            trace.samples.push(sample(&p, start + delta, x, feeds));
            conducting = !conducting;
            a = matrix(case, &p, gate, conducting, sign);
            next = advance(&a, x, h - delta);
        }
        visit(Segment {
            start: segment_start,
            end,
            initial: x,
            matrix: &a,
            feeds: feeds && conducting,
        });
        x = next;
        trace.samples.push(sample(&p, end, x, feeds && conducting));
    }
    // A second row at stop observes the new PWM period's right limit.
    let stop = p.period * p.cycles as f64;
    visit(Segment {
        start: stop,
        end: stop,
        initial: x,
        matrix: &[[0.; 5]; 5],
        feeds: case.buck() || (case.rectifier() && conducting),
    });
    trace
}

pub fn metrics(t: &Trace) -> [f64; 4] {
    let mut area = 0.;
    let mut square = 0.;
    for w in t.samples.windows(2) {
        let ([a, i, _], [b, j, _]) = (w[0], w[1]);
        area += (b - a) * (i + j) / 2.;
        square += (b - a) * (i * i + i * j + j * j) / 3.;
    }
    let duration = t.samples.last().unwrap()[0] - t.samples[0][0];
    let extremum = |col: usize, init: f64, f: fn(f64, f64) -> f64| {
        t.samples.iter().map(|r| r[col]).fold(init, f)
    };
    [
        area / duration,
        (square / duration).sqrt(),
        extremum(1, f64::NEG_INFINITY, f64::max),
        extremum(2, f64::NEG_INFINITY, f64::max) - extremum(2, f64::INFINITY, f64::min),
    ]
}

// Read only timestamps from the observed rows. Mode selection, root finding
// and the continuous state remain independent of the observed waveform.
pub fn waveform_errors(case: Case, observed: &Trace) -> [f64; 4] {
    let matched = observe(case, observed.samples.iter().map(|row| row[0]));
    let actual = metrics(observed);
    let truth = metrics(&matched);
    std::array::from_fn(|j| (actual[j] - truth[j]).abs() / truth[j].abs())
}

pub fn observe(case: Case, times: impl Iterator<Item = f64>) -> Trace {
    let p = case.point();
    let mut matched = Trace::default();
    let mut times = times.peekable();
    walk(case, FINE, |segment| {
        while let Some(&time) = times.peek() {
            if time > segment.end {
                break;
            }
            assert!(time >= segment.start);
            let x = advance(segment.matrix, segment.initial, time - segment.start);
            matched.samples.push(sample(&p, time, x, segment.feeds));
            times.next();
            // First row at the boundary is the left limit; a repeated
            // timestamp belongs to the following mode.
            if time == segment.end && segment.start < segment.end {
                break;
            }
        }
    });
    assert!(
        times.next().is_none(),
        "observation beyond reference trajectory"
    );
    matched
}

pub fn relative_floor(case: Case, reference: &Trace) -> f64 {
    let p = case.point();
    let duration = p.period * p.cycles as f64;
    let intervals = (duration / (p.step / 4.)).ceil() + (reference.samples.len() - 1) as f64;
    let nu = intervals * (f64::EPSILON / 2.);
    nu / (1. - nu)
}

#[test]
fn exact_half_wave_on_three_observation_grids_is_at_the_roundoff_floor() {
    let case = Case::Half;
    let p = case.point();
    let floor = relative_floor(case, &simulate(case, FINE));
    for divisor in [1., 2., 4.] {
        let intervals = (p.period / (p.step / divisor)).round() as usize;
        let exact = simulate(case, intervals);
        let errors = waveform_errors(case, &exact);
        println!("exact half-wave h/{divisor} errors {errors:?}");
        assert!(
            errors.iter().all(|&error| error <= floor),
            "{errors:?} > {floor}"
        );
    }
}

pub fn checked_reference(case: Case) -> Trace {
    let p = case.point();
    let reference = simulate(case, FINE);
    let truth = metrics(&reference);
    let coarse_ref = simulate(case, 2048);
    for (v, w) in metrics(&coarse_ref).into_iter().zip(truth) {
        assert!((v - w).abs() < 1e-5 * w.abs());
    }
    let expected = match case {
        Case::BuckCcm => 0,
        Case::Bridge => 2,
        Case::Pfc | Case::LineDcm => p.cycles,
        Case::LineMixed => 54,
        _ => 1,
    };
    assert_eq!(reference.events.len(), expected);
    assert_eq!(coarse_ref.events.len(), expected);
    for (a, b) in reference.events.iter().zip(coarse_ref.events) {
        assert!((a - b).abs() < 1e-12);
    }
    println!(
        "{case:?} reference {truth:.9?} extinctions {:?}",
        reference.events
    );
    reference
}
