//! Line-cycle measurements for a single-phase diode bridge and boost stage.
use super::cases::{Case, Trace, simulate};
use std::f64::consts::{SQRT_2, TAU};

pub const LABELS: [&str; 5] = ["line RMS", "abs peak", "Vpp", "THD", "PF"];

// The source has no series impedance and iL is zero at both commutations.
// Positive line current flows out of the source's positive terminal.
pub fn signed_line(mut trace: Trace) -> Trace {
    for row in &mut trace.samples {
        if row[0] >= 0.01 {
            row[1] = -row[1];
        }
    }
    trace
}

// A full 50 Hz cycle. Treat recorded current as piecewise linear. Simpson
// quadrature projects its interpolant onto sine/cosine; mean and mean-square
// of the interpolant are exact. THD includes switching harmonics, excluding DC.
pub fn quality(trace: &Trace) -> [f64; 5] {
    let mut area = 0.;
    let mut square = 0.;
    let (mut sine, mut cosine) = (0., 0.);
    for w in trace.samples.windows(2) {
        let ([a, i, _], [b, j, _]) = (w[0], w[1]);
        let h = b - a;
        area += h * (i + j) / 2.;
        square += h * (i * i + i * j + j * j) / 3.;
        for (t, weighted) in [(a, i), ((a + b) / 2., 2. * (i + j)), (b, j)] {
            let (s, c) = (TAU * 50. * t).sin_cos();
            sine += h * weighted * s / 6.;
            cosine += h * weighted * c / 6.;
        }
    }
    let period = 0.02;
    let rms = (square / period).sqrt();
    let fundamental = SQRT_2 * sine.hypot(cosine) / period;
    let harmonic_square = rms * rms - (area / period).powi(2) - fundamental.powi(2);
    // At a pure sinusoid the projection residual can be zero to roundoff.
    let thd = harmonic_square.max(0.).sqrt() / fundamental;
    let pf = SQRT_2 * sine / period / rms;
    let peak = trace.samples.iter().map(|x| x[1].abs()).fold(0., f64::max);
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    for row in &trace.samples {
        min = min.min(row[2]);
        max = max.max(row[2]);
    }
    [rms, peak, max - min, thd, pf]
}

#[test]
fn projections_of_a_shifted_fundamental_third_harmonic_and_dc() {
    let samples = (0..=8192)
        .map(|k| {
            let t = 0.02 * k as f64 / 8192.;
            let wt = TAU * 50. * t;
            [t, 2. + (wt - 0.4).sin() * 3. + (3. * wt).sin(), 0.]
        })
        .collect();
    let [rms, _, _, thd, pf] = quality(&Trace {
        samples,
        events: vec![],
    });
    // Irms² = 2² + (3²+1²)/2 and P = Vrms (3/√2) cos(0.4).
    assert!((rms - 3.).abs() < 1e-6);
    assert!((thd - 1. / 3.).abs() < 1e-6);
    assert!((pf - 0.4_f64.cos() / SQRT_2).abs() < 1e-6);
}

pub fn periodic_reference(case: Case) -> Trace {
    let (expected, first_extinction, last_extinction) = match case {
        Case::LineDcm => (
            [
                1.7993138187,
                5.3019379046,
                2.2632496458,
                0.9645796462,
                0.7196537584,
            ],
            0.0001257976162018634,
            0.019877390518133982,
        ),
        Case::LineMixed => (
            [
                3.3444956208,
                9.2877020450,
                10.5001635385,
                0.6115369273,
                0.8463802537,
            ],
            0.00012633006785957185,
            0.01987897918794874,
        ),
        _ => panic!("not a periodic line operating point"),
    };
    let p = case.point();
    let trajectory = |n| {
        let trace = simulate(case, n);
        for end in [0.01, 0.02] {
            let row = trace.samples.iter().find(|r| r[0] == end).unwrap();
            assert_eq!(row[1], 0., "line crossing at {end} s");
            assert!(
                (row[2] - p.voltage).abs() < 1e-8,
                "periodic link voltage {row:?}"
            );
        }
        // Off intervals that extinguish before their next turn-on, counted
        // from zero in each half line. Remaining complete cycles are CCM.
        let expected_cycles: Vec<_> = (0..p.cycles)
            .filter(|k| case == Case::LineDcm || !(15..28).contains(&(k % 40)))
            .collect();
        let cycles: Vec<_> = trace
            .events
            .iter()
            .map(|t| (t / p.period).floor() as usize)
            .collect();
        assert_eq!(cycles, expected_cycles);
        assert!((trace.events[0] - first_extinction).abs() < 1e-12);
        assert!((trace.events.last().unwrap() - last_extinction).abs() < 1e-12);
        if case == Case::LineMixed {
            // Pulse 14 extinguishes before its next turn-on, while pulse 15
            // carries a positive valley into pulse 16. Repeat on both halves.
            for (half, first_event) in [(0, 0), (40, 27)] {
                let idle = (half + 15) as f64 * p.period - trace.events[first_event + 14];
                let end = (half + 16) as f64 * p.period;
                let valley = trace.samples.iter().find(|r| r[0] == end).unwrap()[1];
                assert!((idle - 5.30980667786e-6).abs() < 1e-12);
                assert!((valley - 0.10622058174).abs() < 1e-9);
            }
        }
        // Integrate Vpk*sin(wt)/L over the first gate pulse from i=0.
        let omega = TAU * 50.;
        let first_peak = p.supply / (p.l * omega) * (1. - (omega * p.period / 2.).cos());
        assert!((trace.samples[n / 2][1] - first_peak).abs() < 1e-12);
        let trace = signed_line(trace);
        let actual = quality(&trace);
        for ((label, value), fixed) in LABELS.iter().zip(actual).zip(expected) {
            assert!(
                (value - fixed).abs() <= 1e-6 * fixed,
                "{case:?} {label}: {value} vs {fixed}"
            );
        }
        // Lossless periodic stage: real line power equals load dissipation.
        let load = trace
            .samples
            .windows(2)
            .map(|w| {
                let ([t, _, v], [u, _, z]) = (w[0], w[1]);
                (u - t) * (v * v + v * z + z * z) / (3. * p.r * 0.02)
            })
            .sum::<f64>();
        let input = p.supply / SQRT_2 * actual[0] * actual[4];
        assert!((input - load).abs() < 1e-6 * load);
        trace
    };
    let coarse = trajectory(2048);
    let fine = trajectory(4096);
    for (a, b) in coarse.events.iter().zip(&fine.events) {
        assert!((a - b).abs() < 1e-12);
    }
    fine
}

#[test]
fn periodic_dcm_and_ccm_boundary_match_line_power_quality_and_ripple() {
    periodic_reference(Case::LineDcm);
    periodic_reference(Case::LineMixed);
}
