//! Avoid stepping through the blocking interval of a current-fed bridge.
use super::*;

// The two conducting diodes must be on opposite arms. Find the positive
// rail by its two cathodes and check both return paths to the negative rail.
pub(super) fn overshot(devices: &[Device], junctions: &[usize], x: &[f64]) -> bool {
    if junctions.len() != 4
        || !junctions
            .iter()
            .all(|&i| matches!(devices[i].kind, Kind::Diode(_)))
    {
        return false;
    }
    let diodes = || junctions.iter().map(|&i| &devices[i]);
    let Some(top) =
        diodes().find(|a| a.conducting && diodes().any(|b| !b.conducting && b.n == a.n))
    else {
        return false;
    };
    let Some(bottom) = diodes().find(|d| d.conducting && d.n != top.n) else {
        return false;
    };
    let (a, b, pos, neg) = (top.p, bottom.n, top.n, bottom.p);
    if a == b || pos == neg || [pos, neg].iter().any(|&rail| rail == a || rail == b) {
        return false;
    }
    let drop = |p, n| {
        diodes().find_map(|d| match d.kind {
            Kind::Diode(vf) if !d.conducting && d.p == p && d.n == n => Some(vf),
            _ => None,
        })
    };
    let (Some(upper), Some(lower)) = (drop(b, pos), drop(neg, a)) else {
        return false;
    };

    // Each AC node has just one external current path. At least one
    // must impose a stored current. Ignore non-loading voltage probes.
    let mut paths = [0, 0];
    let mut series = false;
    for d in devices {
        if matches!(d.kind, Kind::Diode(_) | Kind::Voltmeter) {
            continue;
        }
        for (i, ac) in [a, b].into_iter().enumerate() {
            if d.transformer().is_some_and(|(p, n, _)| p == ac || n == ac) {
                return false;
            }
            if d.p == ac || d.n == ac {
                paths[i] += 1;
                if d.storage().is_some_and(|s| s.variable == Variable::Current)
                    && ![pos, neg].contains(&if d.p == ac { d.n } else { d.p })
                {
                    series = true;
                }
            }
        }
    }
    if !series || paths != [1, 1] {
        return false;
    }

    // With all four off, the differential input resistance is Roff.
    // At held input current, each opposite diode sees (-I Roff - Vdc)/2.
    let current = x[top.branch()] - (node(x, neg) - node(x, a)) / SWITCH_OFF_OHMS;
    let dc = node(x, pos) - node(x, neg);
    -current * SWITCH_OFF_OHMS > dc + 2. * upper.max(lower)
}

// The original proposal already failed the instantaneous check. Keep it
// if clock precision runs out or the tighter proposal fails that check.
pub(super) fn refine(
    mut lo: f64,
    original: f64,
    mut probe: impl FnMut(f64) -> Result<(f64, bool), Error>,
) -> Result<f64, Error> {
    let mut hi = original;
    for _ in 0..56 {
        let mid = lo.midpoint(hi);
        if mid <= lo || mid >= hi {
            break;
        }
        let (m, rejected) = probe(mid)?;
        if m >= 0. {
            lo = mid;
        } else if m < MARGIN_FLOOR {
            hi = mid;
        } else {
            return Ok(if rejected { mid } else { original });
        }
    }
    Ok(original)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exhausted_or_vetoed_turnoff_keeps_verified_time() {
        let at = 1_f64;
        assert_eq!(refine(at.next_down(), at, |_| unreachable!()).unwrap(), at);
        assert_eq!(
            refine(0., at, |_| Ok((MARGIN_FLOOR / 2., false))).unwrap(),
            at
        );
        assert_eq!(
            refine(0., at, |_| Ok((MARGIN_FLOOR / 2., true))).unwrap(),
            0.5
        );
    }
}
