use super::{
    acceptance,
    comparison::circuit,
    reference::{
        cases::{Case, Trace, observe, relative_floor},
        pfc::{LABELS, periodic_reference, quality, signed_line},
    },
};
use litzsim_core::{
    circuit::Document,
    solver::{simulate_exact, simulate_with_warnings},
    waves::Waveform,
};
use serde_json::json;

// Fixed time resolution of the measurement, independent of the integration step.
const EXTINCTION_LIMIT_S: f64 = 0.625e-6;
const EXTINCTION: usize = 5;

const RELATIVE_ERROR_LIMIT: f64 = 1e-3;

fn line_errors(
    case: Case,
    truth: &Trace,
    prepare_record: impl Fn(&mut Trace),
    run_circuit: impl Fn(&Document) -> Waveform,
) -> [[f64; 6]; 3] {
    let p = case.point();
    let mut history = [[0.; 6]; 3];
    for (level, divisor) in [1., 2., 4.].into_iter().enumerate() {
        let mut file = circuit(case, p.step / divisor);
        file["parts"]["V"]["record"] = json!({"current":true});
        let doc = Document::from_bytes(&serde_json::to_vec(&file).unwrap()).unwrap();
        let wave = run_circuit(&doc);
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
        history[level][5] = run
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
    history
}

fn compare_line(case: Case, prepare_record: impl Fn(&mut Trace)) {
    let truth = periodic_reference(case);
    let floor = relative_floor(case, &truth);
    let history = line_errors(case, &truth, prepare_record, |doc| {
        let (wave, warnings, _, _) = simulate_exact(doc, false, |_| false).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        wave
    });
    for (j, name) in LABELS.into_iter().chain(["extinction"]).enumerate() {
        let errors = history.map(|r| r[j]);
        let (budget, limit) = if j == EXTINCTION {
            (truth.events.last().unwrap() * floor, EXTINCTION_LIMIT_S)
        } else {
            (floor, 0.01)
        };
        assert!(
            acceptance::converges(errors, budget),
            "{case:?} {name} convergence: {errors:?}, floor {budget}"
        );
        assert!(
            errors[2] <= limit,
            "{case:?} {name} finest error {} exceeds {limit}",
            errors[2]
        );
    }
}

#[test]
fn periodic_pfc_dcm() {
    compare_line(Case::LineDcm, |_| {});
}

#[test]
fn periodic_pfc_mixed_ccm_dcm() {
    let case = Case::LineMixed;
    let truth = periodic_reference(case);
    let errors = line_errors(
        case,
        &truth,
        |_| {},
        |doc| {
            let (wave, warnings) = simulate_with_warnings(doc, |_| false).unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
            wave
        },
    );
    for (level, divisor) in [1, 2, 4].into_iter().enumerate() {
        for (j, name) in LABELS.into_iter().enumerate() {
            let error = errors[level][j];
            assert!(
                error <= RELATIVE_ERROR_LIMIT,
                "{case:?} h/{divisor} {name} relative error {error} exceeds {RELATIVE_ERROR_LIMIT}"
            );
        }
    }
    assert!(errors[2][EXTINCTION] <= EXTINCTION_LIMIT_S, "{errors:?}");
}

#[test]
#[should_panic(expected = "Vpp convergence")]
fn corrupted_link_voltage_fails_ripple_convergence() {
    compare_line(Case::LineDcm, |run| {
        let midpoint = run
            .samples
            .iter_mut()
            .find(|r| (r[0] - 0.010).abs() < 1e-15)
            .expect("10 ms sample");
        midpoint[2] += 20.;
    });
}
