use super::{
    acceptance,
    comparison::circuit,
    reference::{
        cases::{Case, Trace, observe},
        pfc::{LABELS, periodic_reference, quality, signed_line},
    },
};
use litzsim_core::{circuit::Document, solver::simulate_with_warnings};
use serde_json::json;

// Fixed time resolution of the measurement, independent of the integration step.
const EXTINCTION_LIMIT_S: f64 = 0.625e-6;
const EXTINCTION: usize = 5;

// One tenth of the product accuracy budgets for ripple and other metrics.
const RIPPLE_RELATIVE_ERROR_LIMIT: f64 = 5e-3;
const RELATIVE_ERROR_LIMIT: f64 = 1e-3;

fn compare_line(case: Case, prepare_record: impl Fn(&mut Trace)) {
    let p = case.point();
    let truth = periodic_reference(case);
    let mut history = [[0.; 6]; 3];
    for (level, divisor) in [1., 2., 4.].into_iter().enumerate() {
        let mut file = circuit(case, p.step / divisor);
        file["parts"]["V"]["record"] = json!({"current":true});
        let doc = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
        let (wave, warnings) = simulate_with_warnings(&doc, |_| false).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let [line, link, inductor] = ["V_A", "C_V", "L_A"]
            .map(|name| wave.channels().iter().position(|c| c.name == name).unwrap());
        let mut run = Trace {
            samples: wave.rows().map(|r| [r[0], -r[line], r[link]]).collect(),
            events: wave
                .rows()
                .map(|r| [r[0], r[inductor]])
                .collect::<Vec<_>>()
                .windows(2)
                .filter(|w| w[0][1] > 0. && w[1][1] <= 0.)
                .map(|w| w[1][0])
                .collect(),
        };
        prepare_record(&mut run);
        acceptance::assert_window(run.samples.iter().map(|r| r[0]), p.period * p.cycles as f64);
        let matched = signed_line(observe(case, run.samples.iter().map(|r| r[0])));
        let actual = quality(&run);
        let reference = quality(&matched);
        for j in 0..5 {
            history[level][j] = ((actual[j] - reference[j]) / reference[j]).abs();
        }
        assert_eq!(
            run.events.len(),
            truth.events.len(),
            "{case:?} h/{divisor} events"
        );
        for (t, expected) in run.events.iter().zip(&truth.events) {
            assert_eq!(
                (t / p.period).floor(),
                (expected / p.period).floor(),
                "{case:?} extinction in wrong PWM cycle at {t}"
            );
        }
        history[level][EXTINCTION] = run
            .events
            .iter()
            .zip(&truth.events)
            .map(|(a, b)| (a - b).abs())
            .fold(0., f64::max);
        println!(
            "{case:?} h/{divisor}: metrics={actual:?} events={} errors={:?}",
            run.events.len(),
            history[level]
        );
    }
    for (divisor, errors) in [1, 2, 4].into_iter().zip(history) {
        for (name, error) in LABELS.into_iter().zip(errors) {
            let limit = if name == "Vpp" {
                RIPPLE_RELATIVE_ERROR_LIMIT
            } else {
                RELATIVE_ERROR_LIMIT
            };
            assert!(
                error <= limit,
                "{case:?} h/{divisor} {name} relative error {error} exceeds {limit}"
            );
        }
    }
    assert!(history[2][EXTINCTION] <= EXTINCTION_LIMIT_S, "{history:?}");
}

#[test]
fn periodic_pfc_dcm() {
    compare_line(Case::LineDcm, |_| {});
}

#[test]
fn periodic_pfc_mixed_ccm_dcm() {
    compare_line(Case::LineMixed, |_| {});
}

#[test]
#[should_panic(expected = "Vpp relative error")]
fn corrupted_link_voltage_fails_ripple_accuracy() {
    compare_line(Case::LineDcm, |run| {
        let midpoint = run
            .samples
            .iter_mut()
            .find(|r| (r[0] - 0.010).abs() < 1e-15)
            .expect("10 ms sample");
        midpoint[2] += 20.;
    });
}
