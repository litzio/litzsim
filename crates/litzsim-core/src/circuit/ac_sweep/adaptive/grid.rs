use super::*;

#[derive(Clone, Debug, Serialize)]
pub struct Band {
    pub band: &'static str,
    #[serde(rename = "frequencies_Hz")]
    pub hz: Vec<f64>,
    pub window_s: f64,
}

fn place(first: u64, last: u64, n: usize, wide: bool) -> Vec<u64> {
    let guide = [1., 2., 3., 4., 6., 9., 13., 18., 25., 36., 50.];
    let mut next = first;
    (0..n)
        .map(|i| {
            let u = i as f64 / (n - 1).max(1) as f64;
            let (a, b, t) = if wide {
                let k = ((10. * u) as usize).min(9);
                (guide[k], guide[k + 1], 10. * u - k as f64)
            } else {
                (first as f64, last as f64, u)
            };
            let ideal = a * (b / a).powf(t);
            let k = (ideal.round_ties_even() as u64).clamp(next, last - (n - i - 1) as u64);
            next = k + 1;
            k
        })
        .collect()
}

fn invalid(field: &str) -> Error {
    let mut e = Error::new(
        "invalidGrid",
        "Cannot form distinct coherent AC frequencies",
    );
    e.path = Some(format!("/settings/{field}"));
    e
}

/// Both endpoints must be exact. Narrow spans may require a longer window.
pub fn bands(a: f64, b: f64, n: usize, reference: f64, dt: f64) -> Result<Vec<Band>, Error> {
    if !a.is_finite() || a <= 0. {
        return Err(invalid("from_Hz"));
    }
    if !b.is_finite() || b < a || !(b < reference / 2.) || !(b * dt < 0.5) {
        return Err(invalid("to_Hz"));
    }
    if !(1..=10000).contains(&n) || (n == 1) != (a == b) {
        return Err(invalid("points"));
    }
    let make = |band, hz: Vec<f64>, window_s| Band { band, hz, window_s };
    let mut out = vec![make("high", vec![b], 1. / b)];
    if n == 2 {
        out.push(make("low", vec![a], 1. / a))
    }
    if n > 2 {
        let l = n / 2;
        let h = n - l;
        let wide = b / a >= 1000. && h <= 50 && a * (l as f64) < b / 50.;
        for p in 0..53 {
            let first = 1_u64 << p;
            let d = a / first as f64;
            let k = if wide {
                50
            } else {
                (b / (2. * d)).round_ties_even() as u64
            };
            if k < h as u64 {
                continue;
            }
            if k >= 1 << 53 {
                return Err(invalid("points"));
            }
            let step = b / k as f64;
            let j = if wide {
                1
            } else {
                (k - h as u64 + 1).min(((l + 1) as f64 * a / step).ceil() as u64)
            };
            let mut m = first + l as u64 - 1;
            if j == 0 || j as f64 * step <= m as f64 * d {
                continue;
            }
            if p > 0 {
                m = m.max((j.saturating_sub(2) as f64 * step / d).floor() as u64)
            }
            let high = place(j, k, h, wide)
                .into_iter()
                .map(|i| if i == k { b } else { i as f64 * step })
                .collect();
            let low = place(first, m, l, false)
                .into_iter()
                .map(|i| i as f64 * d)
                .collect();
            out = vec![make("high", high, 1. / step), make("low", low, 1. / d)];
            break;
        }
    }
    let mut prev = 0.;
    let mut count = 0;
    for band in out.iter().rev() {
        let w = band.window_s;
        if !(1. ..(1_u64 << 53) as f64).contains(&(w / dt)) {
            return Err(invalid("points"));
        }
        for &f in &band.hz {
            let cycles = f * w;
            if !(prev < f && f >= a && f <= b && (cycles - cycles.round()).abs() < 1e-6) {
                return Err(invalid("points"));
            }
            prev = f;
            count += 1;
        }
    }
    if count != n {
        return Err(invalid("points"));
    }
    Ok(out)
}

#[test]
fn endpoints_and_coherent_windows() {
    for (a, b) in [
        (100., 1000.),
        (100., 10000.),
        (10., 10000.),
        (100., 100.01),
        (457.1, 481.98),
    ] {
        for n in [2, 3, 5, 21, 100, 501, 10000] {
            let v = bands(a, b, n, 100000., 1e-7).unwrap();
            assert_eq!(v[1].hz[0], a);
            assert_eq!(v[0].hz.last(), Some(&b));
            assert_eq!(v.iter().map(|x| x.hz.len()).sum::<usize>(), n);
        }
    }
    let acs = bands(100., 1000., 21, 10000., 1e-7).unwrap();
    assert_eq!(acs[0].hz[0], 500.);
    assert_eq!(
        acs[1].hz,
        [100., 125., 150., 175., 200., 225., 250., 300., 350., 400.]
    );
    assert!(bands(100., 100., 2, 10000., 1e-7).is_err());
    assert!(bands(100., 5000., 21, 10000., 1e-7).is_err());
}
