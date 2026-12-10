use litzsim_core::{circuit, solver::simulate};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const RELATIVE_TOLERANCE: f64 = 1e-6;
const ZERO_CHANNEL_TOLERANCE: f64 = 1e-12;

type Snapshot = BTreeMap<String, ExampleObservables>;

#[derive(Debug, Deserialize, Serialize)]
struct ExampleObservables {
    rows: usize,
    stop_time_s: f64,
    channels: BTreeMap<String, ChannelObservables>,
}

#[derive(Debug, Deserialize, Serialize)]
struct ChannelObservables {
    average: f64,
    rms: f64,
    minimum: f64,
    maximum: f64,
}

impl ChannelObservables {
    fn values(&self) -> [(&'static str, f64); 4] {
        [
            ("average", self.average),
            ("rms", self.rms),
            ("minimum", self.minimum),
            ("maximum", self.maximum),
        ]
    }
}

fn example_paths(directory: &Path, paths: &mut Vec<PathBuf>) {
    for entry in directory.read_dir().unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            example_paths(&path, paths);
        } else if path.extension().is_some_and(|ext| ext == "litzsim") {
            paths.push(path);
        }
    }
}

fn observe(path: &Path) -> Result<ExampleObservables, String> {
    let document = circuit::open(path)
        .map_err(|error| format!("{error:?}"))?
        .document;
    let wave = simulate(&document, || false).map_err(|error| format!("{error:?}"))?;
    let rows = wave.rows().len();
    let first = wave.rows().next().ok_or("no waveform rows")?;
    let last = wave.rows().next_back().unwrap();
    let stop_time_s = last[0];
    let requested_stop = document.stop_time_s();
    if stop_time_s != requested_stop {
        return Err(format!(
            "stop_time_s: expected requested time {requested_stop:?}, actual {stop_time_s:?}, relative difference {}",
            relative_difference((stop_time_s - requested_stop).abs(), requested_stop),
        ));
    }

    let names: Vec<_> = wave.channels()[1..]
        .iter()
        .map(|c| c.name.clone())
        .collect();
    let mut channels = BTreeMap::new();
    if !names.is_empty() {
        let measured = wave
            .measure(&names, first[0], stop_time_s)
            .map_err(|error| format!("{error:?}"))?;
        for (column, stats) in (1..).zip(measured.channels) {
            // Cursor statistics take the inside limit at either endpoint.
            // Include both endpoint rows in the extrema of the full recording.
            let values = ChannelObservables {
                average: stats.average.unwrap(),
                rms: stats.rms.unwrap(),
                minimum: stats.minimum.unwrap().min(first[column]).min(last[column]),
                maximum: stats.maximum.unwrap().max(first[column]).max(last[column]),
            };
            for (metric, value) in values.values() {
                if !value.is_finite() {
                    return Err(format!(
                        "{} / {metric}: non-finite actual {value}",
                        stats.name
                    ));
                }
            }
            channels.insert(stats.name.to_owned(), values);
        }
    }
    Ok(ExampleObservables {
        rows,
        stop_time_s,
        channels,
    })
}

fn relative_difference(difference: f64, scale: f64) -> String {
    if scale == 0.0 {
        "n/a (zero reference scale)".into()
    } else {
        format!("{:.6e}", difference / scale)
    }
}

fn compare(expected: &Snapshot, actual: &Snapshot, failures: &mut Vec<String>) {
    for (example, baseline) in expected {
        let Some(observed) = actual.get(example) else {
            failures.push(format!(
                "{example}: expected example present, actual missing"
            ));
            continue;
        };
        if baseline.rows != observed.rows {
            let difference = baseline.rows.abs_diff(observed.rows) as f64;
            failures.push(format!(
                "{example} / rows: expected {}, actual {}, relative difference {}",
                baseline.rows,
                observed.rows,
                relative_difference(difference, baseline.rows as f64),
            ));
        }
        if baseline.stop_time_s != observed.stop_time_s {
            let difference = (baseline.stop_time_s - observed.stop_time_s).abs();
            failures.push(format!(
                "{example} / stop_time_s: expected {:?}, actual {:?}, relative difference {}",
                baseline.stop_time_s,
                observed.stop_time_s,
                relative_difference(difference, baseline.stop_time_s),
            ));
        }
        for (channel, reference) in &baseline.channels {
            let Some(observed) = observed.channels.get(channel) else {
                failures.push(format!(
                    "{example} / {channel}: expected channel present, actual missing"
                ));
                continue;
            };
            let scale = reference
                .minimum
                .abs()
                .max(reference.maximum.abs())
                .max(reference.rms);
            let tolerance = if scale == 0.0 {
                ZERO_CHANNEL_TOLERANCE
            } else {
                RELATIVE_TOLERANCE * scale
            };
            for ((metric, expected), (_, actual)) in
                reference.values().into_iter().zip(observed.values())
            {
                let difference = (expected - actual).abs();
                if difference > tolerance {
                    failures.push(format!(
                        "{example} / {channel} / {metric}: expected {expected:?}, actual {actual:?}, relative difference {}, absolute difference {difference:.6e} (limit {tolerance:.6e})",
                        relative_difference(difference, scale),
                    ));
                }
            }
        }
        for channel in observed
            .channels
            .keys()
            .filter(|key| !baseline.channels.contains_key(*key))
        {
            failures.push(format!(
                "{example} / {channel}: expected baseline missing, actual channel present"
            ));
        }
    }
    for example in actual.keys().filter(|key| !expected.contains_key(*key)) {
        failures.push(format!(
            "{example}: expected baseline missing, actual example present"
        ));
    }
}

pub(super) fn check() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let examples = crate_dir.join("../../examples");
    let baseline = crate_dir.join("tests/example_observables/baseline.json");
    let regenerate = std::env::var("LITZSIM_UPDATE_EXAMPLE_OBSERVABLES").as_deref() == Ok("1");
    assert!(
        !regenerate || !cfg!(debug_assertions),
        "regenerate the example baseline with --release"
    );

    let mut paths = Vec::new();
    example_paths(&examples, &mut paths);
    paths.sort();
    assert!(!paths.is_empty(), "no examples found");
    let mut actual = Snapshot::new();
    let mut failures = Vec::new();
    for path in paths {
        let name = path
            .strip_prefix(&examples)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        match observe(&path) {
            Ok(stats) => {
                actual.insert(name, stats);
            }
            Err(error) => failures.push(format!("{name}: {error}")),
        }
    }

    if !regenerate {
        let json = fs::read_to_string(&baseline).expect("read the example baseline");
        let expected: Snapshot = serde_json::from_str(&json).expect("parse the example baseline");
        compare(&expected, &actual, &mut failures);
    }
    assert!(
        failures.is_empty(),
        "example failures:\n{}",
        failures.join("\n")
    );

    if regenerate {
        let json = serde_json::to_string_pretty(&actual).unwrap();
        fs::write(baseline, json + "\n").expect("write the example baseline");
    }
}
