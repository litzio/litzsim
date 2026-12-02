// Both passes through the halving sequence must contract, or all three runs
// must be indistinguishable within the independently budgeted roundoff floor.
pub fn converges(errors: [f64; 3], floor: f64) -> bool {
    errors.iter().all(|e| e.is_finite() && *e >= 0.)
        && (errors.windows(2).all(|w| w[1] <= 0.75 * w[0]) || errors.iter().all(|e| *e <= floor))
}

pub fn passes(errors: [f64; 3], floor: f64, limit: f64) -> bool {
    converges(errors, floor) && errors[2] <= limit
}

pub fn assert_window(mut times: impl Iterator<Item = f64>, stop: f64) {
    assert_eq!(times.next(), Some(0.), "observation start");
    let mut previous = 0.;
    for t in times {
        assert!(t >= previous, "observation times must be nondecreasing");
        previous = t;
    }
    assert_eq!(previous, stop, "observation end");
}

// N roundings at binary64 unit roundoff u = 2^-53, #190.
pub fn roundoff(intervals: usize) -> f64 {
    let nu = intervals as f64 * f64::EPSILON / 2.;
    nu / (1. - nu)
}
