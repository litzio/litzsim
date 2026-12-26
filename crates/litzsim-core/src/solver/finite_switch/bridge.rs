//! Avoid stepping through the blocking interval of a current-fed bridge.
use super::*;

// Each diagonal lists the upper diode followed by the return diode.
pub(super) struct Bridge([[usize; 2]; 2]);

impl Bridge {
    pub(super) fn identify(devices: &[Device], junctions: &[usize]) -> Option<Self> {
        if junctions.len() != 4
            || !junctions
                .iter()
                .all(|&i| matches!(devices[i].kind, Kind::Diode(_)))
        {
            return None;
        }
        let diodes = || junctions.iter().copied();
        // The upper diodes share a cathode. The lower two must share
        // an anode and lead back to the two distinct AC terminals.
        let u = diodes().find(|&i| diodes().any(|j| i != j && devices[i].n == devices[j].n))?;
        let pos = devices[u].n;
        let v = diodes().find(|&i| i != u && devices[i].n == pos)?;
        let (a, b) = (devices[u].p, devices[v].p);
        let lower = |ac| diodes().find(|&i| devices[i].n == ac);
        let (l, m) = (lower(a)?, lower(b)?);
        let neg = devices[l].p;
        if devices[m].p != neg
            || a == b
            || pos == neg
            || [pos, neg].iter().any(|&rail| rail == a || rail == b)
        {
            return None;
        }
        let left = input_path(devices, a, [pos, neg])?;
        let right = input_path(devices, b, [pos, neg])?;
        (left || right).then_some(Self([[u, m], [v, l]]))
    }

    pub(super) fn overshot(&self, devices: &[Device], x: &[f64]) -> bool {
        let [[u, m], [v, l]] = self.0;
        let on = |i: usize| devices[i].conducting;
        let (upper, lower, other, back) = match (on(u), on(m), on(v), on(l)) {
            (true, true, false, false) => (u, m, v, l),
            (false, false, true, true) => (v, l, u, m),
            _ => return false,
        };
        let top = &devices[upper];
        let neg = devices[lower].p;
        let vf = |i: usize| passive_junction(&devices[i]).expect("bridge diode").1;
        // With all four off, the differential input resistance is Roff.
        // At held input current, each opposite diode sees (-I Roff - Vdc)/2.
        let current = x[top.branch()] - (node(x, neg) - node(x, top.p)) / SWITCH_OFF_OHMS;
        let dc = node(x, top.n) - node(x, neg);
        -current * SWITCH_OFF_OHMS > dc + 2. * vf(other).max(vf(back))
    }
}

// None means a missing or ambiguous path. Follow ideal series ammeters
// only while there is exactly one way out, including at their far ends.
fn input_path(devices: &[Device], ac: Node, rails: [Node; 2]) -> Option<bool> {
    let mut at = ac;
    let mut previous = None;
    for _ in 0..devices.len() {
        let mut path = None;
        for (i, d) in devices.iter().enumerate() {
            if Some(i) == previous
                || matches!(d.kind, Kind::Voltmeter)
                || (previous.is_none() && matches!(d.kind, Kind::Diode(_)))
            {
                continue;
            }
            if d.transformer().is_some_and(|(p, n, _)| p == at || n == at) {
                return None;
            }
            if d.p == at || d.n == at {
                if path.is_some() {
                    return None;
                }
                path = Some((i, d));
            }
        }
        let (i, d) = path?;
        at = if d.p == at { d.n } else { d.p };
        if !matches!(d.kind, Kind::Ammeter) {
            return Some(
                d.storage().is_some_and(|s| s.variable == Variable::Current)
                    && !rails.contains(&at),
            );
        }
        previous = Some(i);
    }
    None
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
