use litzsim_core::{
    circuit::{self, Document},
    solver::{simulate, simulate_exact},
    waves::Waveform,
};
use std::path::Path;

fn check_examples(directory: &Path) -> usize {
    let mut count = 0;
    for entry in directory.read_dir().unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            count += check_examples(&path);
        } else if path.extension().is_some_and(|ext| ext == "litzsim") {
            let document = circuit::open(&path).unwrap().document;
            let wave = simulate(&document, || false)
                .unwrap_or_else(|error| panic!("{}: {error:?}", path.display()));
            assert_eq!(
                wave.rows().next_back().unwrap()[0],
                document.stop_time_s(),
                "{}",
                path.display(),
            );
            count += 1;
        }
    }
    count
}

#[test]
fn default_kernel_finishes_every_example() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    assert!(check_examples(&examples) >= 28);
}

fn measures(wave: &Waveform, name: &str) -> [f64; 4] {
    let column = wave.channels().iter().position(|c| c.name == name).unwrap();
    let mut rows = wave.rows();
    let first = rows.next().unwrap();
    let (mut previous, mut time) = (first[column], first[0]);
    let (mut min, mut max) = (previous, previous);
    let (mut integral, mut squares) = (0., 0.);
    for row in rows {
        let value = row[column];
        let h = row[0] - time;
        integral += h * (previous + value) / 2.;
        squares += h * (previous * previous + previous * value + value * value) / 3.;
        min = min.min(value);
        max = max.max(value);
        (previous, time) = (value, row[0]);
    }
    let duration = time - first[0];
    [
        integral / duration,
        (squares / duration).sqrt(),
        max.abs().max(min.abs()),
        max - min,
    ]
}

#[test]
fn default_kernel_matches_exact_observables() {
    for (input, channels) in [
        (
            include_bytes!("../../../examples/clamp-buck.litzsim").as_slice(),
            ["VC_V", "L1_A"],
        ),
        (
            include_bytes!("../../../examples/boost-dcm.litzsim").as_slice(),
            ["VC_V", "L1_A"],
        ),
        (
            include_bytes!("../../../examples/synchronous-buck.litzsim").as_slice(),
            ["VC_V", "L1_A"],
        ),
    ] {
        let document = Document::from_bytes(input).unwrap();
        let actual = simulate(&document, || false).unwrap();
        let (reference, _, _, _) = simulate_exact(&document, false, |_| false).unwrap();
        for channel in channels {
            let expected = measures(&reference, channel);
            for (index, got) in measures(&actual, channel).into_iter().enumerate() {
                let scale = expected[index].abs().max(0.01 * expected[2]);
                let tolerance = if index == 3 { 0.05 } else { 0.01 };
                assert!(
                    (got - expected[index]).abs() <= tolerance * scale,
                    "{channel} metric {index}: {got} vs {}",
                    expected[index],
                );
            }
        }
    }
}

#[test]
fn default_kernel_uses_backward_euler_for_every_rc_step() {
    let mut input: serde_json::Value =
        serde_json::from_str(include_str!("../../../examples/rc.litzsim")).unwrap();
    input["simulation"]["integrationMethod"] = "backwardEuler".into();
    input["parts"]["C1"]["parameters"]["esr_ohm"] = 0.into();
    let document = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    let wave = simulate(&document, || false).unwrap();
    let mut voltage = 0.;
    for row in wave.rows().skip(1) {
        // 10 us / (1 kΩ × 1 µF) = 0.01.
        voltage = (voltage + 0.01 * 5.) / 1.01;
        assert!((row[1] - voltage).abs() < 1e-11);
    }
}
