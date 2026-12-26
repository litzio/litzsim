//! Avoid stepping through the blocking interval of a current-fed bridge.
use super::*;

// Each diagonal lists the upper diode followed by the return diode.
pub(super) struct Bridge([[usize; 2]; 2]);

impl Bridge {
    pub(super) fn identify(devices: &[Device], junctions: &[usize]) -> Option<Self> {
        #[cfg(test)]
        if tests::SKIP_ONCE.replace(false) {
            return None;
        }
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

    // Unequal drops can leave a single diode on. Until a diagonal
    // conducts, the input current can still depend on off-state leakage.
    pub(super) fn has_conducting_pair(&self, devices: &[Device]) -> bool {
        self.0
            .iter()
            .any(|&[a, b]| devices[a].conducting && devices[b].conducting)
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
    thread_local! {
        pub(super) static SKIP_ONCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn run_value(input: &serde_json::Value) -> Waveform {
        let document = Document::from_bytes(&serde_json::to_vec(input).unwrap()).unwrap();
        crate::solver::simulate(&document, || false).unwrap()
    }

    fn reversing_bridge() -> serde_json::Value {
        use serde_json::{Value, json};
        let mut input: Value =
            serde_json::from_str(include_str!("../../../../../examples/diode-bridge.litzsim"))
                .unwrap();
        input["nets"]["acPlus"][0] = json!("L.n");
        input["nets"]["src"] = json!(["V.p", "L.p"]);
        input["layout"]["L"] = json!({"x":2,"y":2});
        let parts = &mut input["parts"];
        for i in 1..=4 {
            let d = &mut parts[format!("D{i}")];
            d["parameters"]["forwardVoltage_V"] = json!(1.);
            d["record"] = json!({"current":true,"voltage":true});
        }
        input["simulation"] = json!({"timeStep_s":0.5e-6,"stopTime_s":500e-6});
        input["parts"]["V"]["parameters"] =
            json!({"frequency_Hz":10000,"amplitude_V":100,"internalResistance_ohm":0});
        input["parts"]["R"]["parameters"]["resistance_ohm"] = json!(3);
        input["parts"]["L"] = json!({
            "type":"inductor","parameters":{"inductance_H":2e-6,"initialCurrent_A":0},
            "record":{"current":true,"voltage":true}
        });
        input
    }

    #[test]
    fn bridge_reversal_resolves_both_edges_even_with_a_series_ammeter() {
        use serde_json::json;
        let mut input = reversing_bridge();
        for meter in [false, true] {
            if meter {
                input["parts"]["X"] = json!({"type":"ammeter","parameters":{}});
                input["layout"]["X"] = json!({"x":4,"y":2});
                input["nets"]["acPlus"][0] = json!("X.n");
                input["nets"]["mid"] = json!(["L.n", "X.p"]);
            }
            let wave = run_value(&input);
            let edges: Vec<_> = wave
                .rows()
                .zip(wave.rows().skip(1))
                .filter_map(|(a, b)| (a[0] == b[0]).then_some(a[0]))
                .collect();
            // At 1/32 step there is a first turn-on, then nine reversals.
            // Forcing both pairs to swap at one time would lose nine edges.
            assert_eq!(edges.len(), 19);
            for reversal in edges[1..].chunks_exact(2) {
                let width = reversal[1] - reversal[0];
                assert!(width > 0. && width < 10e-12, "{reversal:?}");
            }
        }
    }

    #[test]
    fn unequal_forward_drops_allow_a_single_diode_between_pairs() {
        use serde_json::json;
        let mut input = reversing_bridge();
        input["simulation"] = json!({"timeStep_s":5e-6,"stopTime_s":5e-3});
        input["parts"]["V"]["parameters"] =
            json!({"frequency_Hz":1000,"amplitude_V":200,"internalResistance_ohm":0});
        input["parts"]["L"]["parameters"]["inductance_H"] = json!(10e-6);
        input["parts"]["R"]["parameters"]["resistance_ohm"] = json!(4.);
        for drops in [
            [1.5, 1.53, 1.53, 1.5],
            [1.53, 1.5, 1.5, 1.53],
            [1.53, 1.5, 1.5, 1.5],
        ] {
            for (i, vf) in drops.into_iter().enumerate() {
                input["parts"][format!("D{}", i + 1)]["parameters"]["forwardVoltage_V"] = json!(vf);
            }
            let wave = run_value(&input);
            assert_eq!(wave.last_time(), Some(5e-3));
            // A reversal may split into several edges. Check the conducting
            // diagonal at every source peak, independent of that subdivision.
            let columns = ["D1_A", "D2_A", "D3_A", "D4_A"]
                .map(|name| wave.channels().iter().position(|c| c.name == name).unwrap());
            for half in 0..10 {
                let peak = (half as f64 + 0.5) * 0.5e-3;
                let row = wave.rows().find(|r| (r[0] - peak).abs() < 1e-12).unwrap();
                let positive = half % 2 == 0;
                assert_eq!(
                    columns.map(|i| row[i] > 1.),
                    [positive, !positive, positive, !positive],
                    "{drops:?} at {peak}"
                );
            }
        }
    }

    #[test]
    fn bridge_without_series_current_or_with_a_shunt_keeps_original_samples() {
        use serde_json::json;
        let mut resistive = reversing_bridge();
        resistive["parts"]["L"] = json!({
            "type":"resistor","parameters":{"resistance_ohm":0.1},
            "record":{"current":true,"voltage":true}
        });
        let mut shunt = reversing_bridge();
        shunt["parts"]["X"] = json!({"type":"resistor","parameters":{"resistance_ohm":1e7}});
        shunt["layout"]["X"] = json!({"x":17,"y":5});
        shunt["nets"]["acMinus"]
            .as_array_mut()
            .unwrap()
            .push(json!("X.p"));
        shunt["nets"]["dcPlus"]
            .as_array_mut()
            .unwrap()
            .push(json!("X.n"));
        // Compare the same document on this machine: even a last-bit
        // difference in a sine sample changes a stored whole-wave hash.
        // This cannot detect common search changes that affect both runs alike.
        for (input, rows) in [(resistive, 1061), (shunt, 1023)] {
            let wave = run_value(&input);
            SKIP_ONCE.set(true);
            let reference = run_value(&input);
            assert!(!SKIP_ONCE.get());
            assert_eq!(wave.rows().len(), rows);
            assert_eq!(reference.rows().len(), rows);
            for (i, (actual, expected)) in wave.rows().zip(reference.rows()).enumerate() {
                assert!(
                    actual
                        .iter()
                        .map(|x| x.to_bits())
                        .eq(expected.iter().map(|x| x.to_bits())),
                    "row {i} at {}",
                    actual[0]
                );
            }
        }
    }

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
