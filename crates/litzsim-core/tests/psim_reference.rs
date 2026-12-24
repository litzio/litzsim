use litzsim_core::{circuit, solver::simulate_with_details};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Deserialize)]
struct Case {
    circuit: String,
    source: String,
    psim_version: String,
    psim_step: String,
    step_s: f64,
    window_s: [f64; 2],
    sampling: Sampling,
    channels: BTreeMap<String, Metrics>,
}

#[derive(Deserialize)]
enum Sampling {
    TimeWeighted,
    RightGrid,
}

#[derive(Deserialize)]
struct Metrics {
    mean: f64,
    rms: f64,
    peak: f64,
    ripple: f64,
}

impl Case {
    fn samples<'a>(&self, mut rows: Vec<&'a [f64]>) -> Vec<&'a [f64]> {
        let [start, end] = self.window_s;
        match self.sampling {
            Sampling::TimeWeighted => {
                // plot_cllc_reference.py uses the inside limits at the two
                // grid-aligned endpoints and both sides of interior events.
                let first = rows.iter().rposition(|r| r[0] == start).unwrap();
                let last = rows.iter().position(|r| r[0] == end).unwrap();
                rows.truncate(last + 1);
                rows.drain(..first);
            }
            Sampling::RightGrid => {
                // diode_vf.py uses one right limit per grid time, starting at h.
                rows.reverse();
                rows.dedup_by(|a, b| a[0] == b[0]);
                rows.reverse();
                rows.remove(0);
                assert_eq!(start, self.step_s);
                assert_eq!(rows.len(), (end / self.step_s).round() as usize);
                for (i, row) in rows.iter().enumerate() {
                    let time = (i + 1) as f64 * self.step_s;
                    assert!((row[0] - time).abs() <= 1e-14, "{} at {time}", self.circuit);
                }
            }
        }
        rows
    }

    fn measure(&self, rows: &[&[f64]], column: usize) -> Metrics {
        let average = |f: fn(f64) -> f64| match self.sampling {
            Sampling::TimeWeighted => {
                // Integrate the squared samples by trapezoids for RMS.
                // Waveform::measure instead squares the linear interpolant.
                let area: f64 = rows
                    .windows(2)
                    .map(|pair| {
                        let [a, b] = [pair[0], pair[1]];
                        (b[0] - a[0]) * (f(a[column]) + f(b[column])) / 2.0
                    })
                    .sum();
                area / (self.window_s[1] - self.window_s[0])
            }
            Sampling::RightGrid => {
                rows.iter().map(|r| f(r[column])).sum::<f64>() / rows.len() as f64
            }
        };
        let values = rows.iter().map(|r| r[column]);
        let min = values.clone().fold(f64::INFINITY, f64::min);
        let max = values.fold(f64::NEG_INFINITY, f64::max);
        Metrics {
            mean: average(|x| x),
            rms: average(|x| x * x).sqrt(),
            peak: min.abs().max(max.abs()),
            ripple: max - min,
        }
    }
}

#[test]
fn recorded_psim_observables() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data =
        fs::read(root.join("crates/litzsim-core/tests/psim_reference/reference.json")).unwrap();
    let cases: [Case; 4] = serde_json::from_slice(&data).unwrap();
    for case in cases {
        let file = &case.circuit;
        assert!(root.join(&case.source).is_file(), "{file}: {}", case.source);
        assert!(case.psim_version.starts_with("2026.1") && !case.psim_step.is_empty());
        assert!(!case.channels.is_empty());
        let doc = circuit::open(&root.join(file)).unwrap().document;
        let (wave, _, step) = simulate_with_details(&doc, |_| false).unwrap();
        assert_eq!(step.requested_s, case.step_s, "{file}");
        assert_eq!(step.applied_s, case.step_s, "{file}");
        assert_eq!(doc.stop_time_s(), case.window_s[1], "{file}");
        assert_eq!(
            wave.rows().next_back().unwrap()[0],
            doc.stop_time_s(),
            "{file}"
        );
        let rows = case.samples(wave.rows().collect());
        for (name, psim) in &case.channels {
            let column = wave
                .channels()
                .iter()
                .position(|c| &c.name == name)
                .unwrap_or_else(|| panic!("{file}: missing {name}"));
            let actual = case.measure(&rows, column);
            let mean_scale = if psim.mean.abs() < 0.01 * psim.rms {
                psim.rms
            } else {
                psim.mean.abs()
            };
            for (metric, expected, value, scale, tolerance) in [
                ("mean", psim.mean, actual.mean, mean_scale, 0.01),
                ("RMS", psim.rms, actual.rms, psim.rms, 0.01),
                ("peak", psim.peak, actual.peak, psim.peak, 0.01),
                ("ripple", psim.ripple, actual.ripple, psim.ripple, 0.05),
            ] {
                let limit = tolerance * scale;
                assert!(
                    (value - expected).abs() <= limit,
                    "{file} / {name} / {metric}: PSIM {expected}, LitzSim {value}, absolute limit {limit}"
                );
            }
        }
    }
}
