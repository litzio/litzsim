//! Continuous, test-only state transition. No solver or circuit imports.
pub mod cases;
pub mod cllc;
pub mod coupled;
pub mod pfc;
pub type State = [f64; 5];
pub type Matrix = [State; 5];

fn product<const N: usize>(a: &[[f64; N]; N], x: [f64; N]) -> [f64; N] {
    a.map(|row| row.iter().zip(x).map(|(v, w)| v * w).sum())
}

// Taylor action of exp(h A). With ||h A||_inf <= 1 the omitted
// operator tail after degree 20 is at most e/21! in exact arithmetic.
pub fn advance<const N: usize>(a: &[[f64; N]; N], mut x: [f64; N], h: f64) -> [f64; N] {
    let norm = a
        .iter()
        .map(|row| row.iter().map(|v| v.abs()).sum::<f64>())
        .fold(0., f64::max);
    let n = (norm * h.abs()).ceil().max(1.) as usize;
    for _ in 0..n {
        let mut term = x;
        for k in 1..=20 {
            term = product(a, term).map(|v| v * (h / n as f64) / k as f64);
            for j in 0..N {
                x[j] += term[j];
            }
        }
    }
    x
}

// First sign change in a bracket known to contain a single crossing.
pub fn crossing<const N: usize>(
    a: &[[f64; N]; N],
    x: [f64; N],
    h: f64,
    margin: impl Fn([f64; N]) -> f64,
) -> f64 {
    let (mut lo, mut hi) = (0., h);
    assert!(margin(x) >= 0. && margin(advance(a, x, h)) <= 0.);
    for _ in 0..52 {
        let mid = (lo + hi) * 0.5;
        if margin(advance(a, x, mid)) > 0. {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

#[test]
fn exponential_and_extinction_match_elementary_solutions() {
    let mut a = [[0.; 5]; 5];
    let x = [0., 0., 0., 0., 1.];
    for (decay, drive) in [(4., 12.), (7., 14.)] {
        // normalized RC charge and driven series RL
        a[0][0] = -decay;
        a[0][4] = drive;
        let expected = drive / decay * (1. - (-decay * 0.3_f64).exp());
        assert!((advance(&a, x, 0.3)[0] - expected).abs() < 3e-14);
    }
    a[0] = [0., 0., 0., 0., 2e3];
    let peak = advance(&a, x, 50e-6);
    a[0][4] = -3e3;
    let root = crossing(&a, peak, 50e-6, |s| s[0]);
    assert!((peak[0] - 0.1).abs() < 1e-15 && (root - 0.1 / 3e3).abs() < 1e-18);
    a[0] = [0., -2., 0., 0., 0.];
    a[1][0] = 2.;
    let y = advance(&a, [1., 0., 0., 0., 1.], 0.3);
    assert!((y[0] - 0.6_f64.cos()).abs() < 1e-14 && (y[1] - 0.6_f64.sin()).abs() < 1e-14);
}

#[test]
fn lossless_coupled_lc_matches_both_normal_modes() {
    // Two closed LC loops, currents entering dots. Reversing a winding
    // reverses mutual voltage. Equal L and C give sum/difference modes.
    for m in [-0.4, 0.4] {
        let mut a = [[0.; 5]; 5];
        let det = 1. - m * m;
        a[0][2] = -1. / det;
        a[0][3] = m / det;
        a[1][2] = m / det;
        a[1][3] = -1. / det;
        a[2][0] = 1.;
        a[3][1] = 1.;
        let y = advance(&a, [0., 0., 1., 0., 1.], 2.);
        for polarity in [-1., 1.] {
            let w = 1. / (1. + polarity * m).sqrt();
            assert!((y[2] + polarity * y[3] - (2. * w).cos()).abs() < 2e-14);
            assert!((y[0] + polarity * y[1] + w * (2. * w).sin()).abs() < 2e-14);
        }
    }
}
