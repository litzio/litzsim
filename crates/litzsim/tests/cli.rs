use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

#[path = "../../../tests/support/save_test.rs"]
mod save_test;

// Low-priority solvers can be delayed by CPU load. Bound polling for hangs
// separately from the latency checks on individual CLI calls.
const SOLVER_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new(name: &str) -> Self {
        let parent = std::env::temp_dir();
        for suffix in 0u64.. {
            let path = parent.join(format!(
                "litzsim-cli-{name}-{}-{suffix}",
                std::process::id()
            ));
            match std::fs::create_dir(&path) {
                Ok(()) => {
                    let directory = Self(path.join("work"));
                    std::fs::create_dir(&directory.0).expect("create test working directory");
                    return directory;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create test directory: {e}"),
            }
        }
        unreachable!()
    }

    fn temporary_root(&self) -> &Path {
        self.0.parent().expect("test temporary directory")
    }

    fn command(&self) -> Command {
        self.command_for(Path::new(env!("CARGO_BIN_EXE_litzsim")))
    }

    fn serve(&self) -> (Child, ChildStdin, BufReader<ChildStdout>) {
        let mut child = self
            .command()
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        (child, input, output)
    }

    fn command_for(&self, exe: &Path) -> Command {
        let mut command = Command::new(exe);
        command
            .env("TMP", self.temporary_root())
            .env("TEMP", self.temporary_root())
            .env("TMPDIR", self.temporary_root());
        command
    }

    fn run(&self, args: &[&str], ok: bool) -> Value {
        let output = self
            .command()
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(output.status.success(), ok, "{response}");
        assert_eq!(response["ok"], ok);
        response
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.temporary_root());
    }
}

#[test]
fn average_buck_publishes_only_checked_new_files() {
    let dir = TestDirectory::new("average-buck");
    let file = "original.litzsim";
    let out = "average.litzsim";
    let src = dir.0.join(file);
    let dst = dir.0.join(out);
    for (bytes, warnings) in [
        (include_str!("../../../examples/buck.litzsim"), 1),
        (
            include_str!("../../../examples/buck-voltage-loop.litzsim"),
            1,
        ),
        (include_str!("../../../examples/buck-dual-loop.litzsim"), 1),
    ] {
        std::fs::write(&src, bytes).unwrap();
        let reply = dir.run(&["average-buck", file, out], true);
        assert_eq!(reply["warnings"].as_array().unwrap().len(), warnings);
        let c = &reply["comparison"];
        assert!(c["endVoltageErrorPercent"].as_f64().unwrap() <= 1.);
        for key in ["voltage", "current"] {
            let peak = &c[key];
            let ratio = 100. * peak["maxDifference"].as_f64().unwrap()
                / peak["originalEndMean"].as_f64().unwrap();
            assert!((ratio - peak["percentOfOriginalEndMean"].as_f64().unwrap()).abs() < 1e-10);
            assert!(peak["to_s"].as_f64().unwrap() > peak["from_s"].as_f64().unwrap());
        }
        let copy: Value = serde_json::from_slice(&std::fs::read(&dst).unwrap()).unwrap();
        assert_eq!(copy["version"], 37);
        assert_eq!(
            copy["parts"]["L1"]["parameters"]["initialCurrent_A"].as_f64(),
            Some(0.)
        );
        if copy["parts"]["PWM"]["type"] == "constant" {
            assert_eq!(copy["parts"]["PWM"]["parameters"]["value"], "Vout/Vin");
        }
        dir.run(&["average-buck", file, file], false);
        assert_eq!(std::fs::read_to_string(&src).unwrap(), bytes);
        std::fs::remove_file(&dst).unwrap();
    }
    std::fs::write(
        &src,
        include_bytes!("../../../examples/buck-transfer-function.litzsim"),
    )
    .unwrap();
    let reply = dir.run(&["average-buck", file, out], false);
    assert_eq!(reply["error"]["reason"], "unsupportedBuckControl");
    assert_eq!(reply["error"]["targetId"], "CMP");
    assert!(!dst.exists());
}

#[test]
fn average_buck_preserves_missing_placement() {
    let dir = TestDirectory::new("buck-placement");
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    source.as_object_mut().unwrap().remove("routes");
    source["layout"].as_object_mut().unwrap().remove("C1");
    std::fs::write(dir.0.join("in.litzsim"), source.to_string()).unwrap();
    dir.run(&["average-buck", "in.litzsim", "out.litzsim"], true);
    let copy: Value =
        serde_json::from_slice(&std::fs::read(dir.0.join("out.litzsim")).unwrap()).unwrap();
    assert!(copy["layout"].get("C1").is_none());
    dir.run(&["run", "out.litzsim", "out.litzwave"], true);
}

#[test]
fn average_buck_checks_destination_before_end_voltage_and_publishes_neither_failure() {
    let dir = TestDirectory::new("buck-end-voltage");
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    source["simulation"]["stopTime_s"] = json!(50e-6);
    std::fs::write(dir.0.join("in.litzsim"), source.to_string()).unwrap();
    let existing = dir.run(&["average-buck", "in.litzsim", "in.litzsim"], false);
    assert_eq!(existing["error"]["code"], "fileExists");
    let refused = dir.run(&["average-buck", "in.litzsim", "out.litzsim"], false);
    assert_eq!(refused["error"]["reason"], "buckEndVoltage");
    assert_eq!(refused["error"]["targetId"], "C1");
    assert!(!dir.0.join("out.litzsim").exists());
}

#[test]
fn transformer_file_runs_measures_and_round_trips_through_save() {
    let folder = TestDirectory::new("transformer");
    let file = "transformer.litzsim";
    let source = include_bytes!("../../../examples/ideal-transformer.litzsim");
    let path = folder.0.join(file);
    std::fs::write(&path, source).unwrap();
    let inspected = folder.run(&["inspect", file, "--json"], true);
    let layout = folder.run(&["layout", file, "--json"], true);
    assert_eq!(layout["revision"], inspected["revision"]);
    assert_eq!(layout["issues"], json!([]));
    let symbols = layout["symbols"].as_array().unwrap();
    let transformer = symbols.iter().find(|symbol| symbol["id"] == "T1").unwrap();
    let catalog = folder.run(&["parts", "idealTransformer"], true);
    assert_eq!(
        transformer["parameterUnits"],
        json!({ "turnsRatio": catalog["part"]["parameters"]["turnsRatio"]["unit"] })
    );
    for pin in ["T1.p1", "T1.n1", "T1.p2", "T1.n2"] {
        assert_eq!(layout["pins"][pin]["netId"], inspected["pinNets"][pin]);
    }
    assert_eq!(
        inspected["transformerConventions"]["T1"]["voltageRelation"],
        "v1 = n * v2"
    );
    assert_eq!(
        inspected["transformerConventions"]["T1"]["dotPins"],
        json!(["p1", "p2"])
    );
    assert_eq!(std::fs::read(&path).unwrap(), source);

    let wave = "transformer.litzwave";
    folder.run(&["run", file, wave], true);
    let stats = folder.run(
        &[
            "measure",
            wave,
            "--channel",
            "VM1_V",
            "--channel",
            "AM1_A",
            "--from",
            "0",
            "--to",
            "4e-6",
        ],
        true,
    );
    assert!((stats["channels"][0]["average"].as_f64().unwrap() - 8.0).abs() < 1e-12);
    assert!((stats["channels"][1]["average"].as_f64().unwrap() - 4.0).abs() < 1e-12);
    let unknown_channel = folder.run(
        &[
            "measure",
            wave,
            "--channel",
            "VM1",
            "--from",
            "0",
            "--to",
            "4e-6",
        ],
        false,
    );
    assert_eq!(unknown_channel["error"]["code"], "invalidWaveRequest");
    assert_eq!(
        unknown_channel["error"]["message"],
        "Unknown waveform channel"
    );
    assert_eq!(
        unknown_channel["error"]["availableChannels"],
        json!(["time", "AM1_A", "VM1_V"])
    );

    for (before, after, target, message, field, expected) in [
        (
            "T1.p1",
            "T1.bad",
            "T1.bad",
            "unknown terminal",
            "validTerminals",
            json!(["p1", "n1", "p2", "n2"]),
        ),
        (
            r#""voltmeter""#,
            r#""voltageMeter""#,
            "VM1",
            "unsupported part type: voltageMeter",
            "validPartTypes",
            json!(litzsim_core::circuit::PART_KINDS),
        ),
        (
            r#""type": "voltmeter","#,
            r#""type": "voltmeter", "record": {"voltage":true},"#,
            "VM1",
            "part does not support waveform recording",
            "alwaysRecorded",
            json!("voltage"),
        ),
    ] {
        let invalid = std::str::from_utf8(source).unwrap().replace(before, after);
        std::fs::write(folder.0.join("invalid.litzsim"), invalid).unwrap();
        let response = folder.run(&["inspect", "invalid.litzsim", "--json"], false);
        let error = &response["error"];
        assert_eq!(error["code"], "invalidCircuit");
        assert_eq!(error["targetId"], target);
        assert_eq!(error["message"], message);
        assert_eq!(error[field], expected);
    }

    let ops = folder.0.join("ops.json");
    let apply = || {
        folder.run(
            &[
                "apply",
                file,
                "--expect",
                inspected["revision"].as_str().unwrap(),
                "--ops",
                "ops.json",
            ],
            true,
        )
    };
    std::fs::write(
        &ops,
        br#"[{"op":"setParameter","id":"T1","key":"turnsRatio","value":1.5},
        {"op":"rotate","id":"T1"},{"op":"mirror","id":"T1","axis":"horizontal"}]"#,
    )
    .unwrap();
    let saved = apply();
    let reopened = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(reopened["document"], saved["document"]);
    assert_eq!(reopened["pinNets"], inspected["pinNets"]);
    assert_eq!(
        reopened["document"]["parts"]["T1"]["parameters"]["turnsRatio"],
        1.5
    );
    assert_eq!(reopened["document"]["layout"]["T1"]["rotation"], 90);
    assert_eq!(reopened["document"]["layout"]["T1"]["mirror"], "horizontal");

    let mut unsupported = reopened["document"].clone();
    unsupported["parts"]["V1"]["parameters"]["internalResistance_ohm"] = json!(0);
    std::fs::write(path, unsupported.to_string()).unwrap();
    let rejected = folder.run(&["run", file, "unsupported.litzwave"], false);
    assert_eq!(rejected["error"]["code"], "invalidCircuit");
    assert_eq!(rejected["error"]["targetId"], "T1");
    assert!(
        rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("p1/n1: ideal voltage source V1 is directly in parallel")
    );
    assert!(!folder.0.join("unsupported.litzwave").exists());
}

#[test]
fn parts_catalog_authors_a_sine_transformer_circuit() {
    let folder = TestDirectory::new("discovery");
    let listing = folder.run(&["parts"], true);
    let parts = listing["parts"].as_array().unwrap();
    let kinds: std::collections::BTreeSet<_> = parts
        .iter()
        .map(|part| part["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds.len(), parts.len());
    assert_eq!(
        kinds,
        litzsim_core::circuit::PART_KINDS.iter().copied().collect()
    );
    // Clearing one of these in an editor fills in the default. Every other number asks.
    let mut auxiliary = Vec::new();
    for part in parts {
        let kind = part["type"].as_str().unwrap();
        for (name, metadata) in part["parameters"].as_object().unwrap() {
            assert_eq!(
                metadata["default"], part["defaultParameters"][name],
                "{kind}.{name}"
            );
            let fields = metadata["fields"].as_object();
            for (name, metadata) in [(name, metadata)]
                .into_iter()
                .chain(fields.into_iter().flatten())
            {
                if metadata["auxiliary"] == true {
                    auxiliary.push(format!("{kind}.{name}"));
                }
            }
        }
    }
    auxiliary.sort();
    assert_eq!(
        auxiliary,
        [
            "capacitor.esr_ohm",
            "capacitor.initialVoltage_V",
            "carrier.phase_deg",
            "dc.internalResistance_ohm",
            "digitalPwm.initialDuty",
            "diode.forwardVoltage_V",
            "diode.onResistance_ohm",
            "inductor.dcr_ohm",
            "inductor.initialCurrent_A",
            "integrator.initialValue",
            "integrator.phase_deg",
            "nmos.bodyDiodeForwardVoltage_V",
            "nmos.onResistance_ohm",
            "pi.initialIntegral",
            "pi.phase_deg",
            "ramp.phase_deg",
            "sampler.phase_deg",
            "sine.internalResistance_ohm",
            "sine.phase_deg",
            "step.phase_deg",
        ]
    );
    let mut pin_units = Vec::new();
    for part in parts {
        for pin in part["pins"].as_array().unwrap() {
            if let Some(unit) = pin.get("unit") {
                pin_units.push(format!(
                    "{}.{} {}",
                    part["type"].as_str().unwrap(),
                    pin["name"].as_str().unwrap(),
                    unit.as_str().unwrap()
                ));
            }
        }
    }
    pin_units.sort();
    assert_eq!(
        pin_units,
        [
            "alphaBetaToDq.theta rad",
            "atan2.out rad",
            "cos.in rad",
            "dqToAlphaBeta.theta rad",
            "phaseShiftPwm.frequency Hz",
            "phaseShiftPwm.phase deg",
            "phaseShiftPwm.phase3 deg",
            "phaseShiftPwm.phase4 deg",
            "phaseShiftPwm.phase5 deg",
            "phaseShiftPwm.phase6 deg",
            "sin.in rad",
            "sine.theta rad",
            "variableResistor.r ohm",
        ]
    );
    let functions = folder.run(&["functions"], true);
    let (mut child, mut input, mut output) = folder.serve();
    writeln!(input, "{}", json!({"op": "functions"})).unwrap();
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    drop(input);
    assert!(child.wait().unwrap().success());
    assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), functions);
    let entry = |name: &str| {
        functions["functions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(entry("atan2")["signature"], "atan2(y, x)");
    assert_eq!(entry("ln")["aliases"], json!(["log"]));
    assert!(entry("max")["maxArguments"].is_null());
    assert_eq!(entry("tf")["contexts"], json!(["sExpression"]));
    assert_eq!(functions["constants"][1]["name"], "s");
    assert_eq!(functions["constants"][2]["name"], "inf");
    assert_eq!(functions["constants"][2]["contexts"], json!(["limit"]));
    let pi = folder.run(&["parts", "pi"], true)["part"].clone();
    assert_eq!(pi["defaultParameters"]["min"], "-inf");
    assert_eq!(pi["defaultParameters"]["max"], "inf");

    let transfer = folder.run(&["parts", "transferFunction"], true)["part"].clone();
    for key in ["numerator", "denominator"] {
        assert!(transfer["parameters"][key]["default"].is_null());
        assert!(
            transfer["parameters"][key]["usedWhen"]
                .as_str()
                .unwrap()
                .contains("instead of expression")
        );
    }

    let sine = folder.run(&["parts", "sine"], true)["part"].clone();
    let transformer = folder.run(&["parts", "idealTransformer"], true)["part"].clone();
    assert_eq!(sine["parameters"]["amplitude_V"]["unit"], "V");
    assert_eq!(
        sine["recordableWithTheta"],
        json!(["voltage", "current", "output"])
    );
    assert_eq!(sine["outputRecording"][0]["channel"], "<ID>_theta");
    assert_eq!(sine["outputRecording"][0]["unit"], "rad");
    let clarke = parts
        .iter()
        .find(|part| part["type"] == "abcToAlphaBeta")
        .unwrap();
    assert_eq!(
        clarke["outputRecording"][2]["enabledWhen"],
        "zeroSequence is on"
    );
    assert_eq!(
        transformer["transformerConvention"]["dotPins"],
        json!(["p1", "p2"])
    );

    let from_catalog =
        |part: &Value| json!({"type": part["type"], "parameters": part["defaultParameters"]});
    let mut source = from_catalog(&sine);
    source["parameters"]["internalResistance_ohm"] = json!(1);
    let mut ratio = from_catalog(&transformer);
    ratio["parameters"]["turnsRatio"] = json!(0.9);
    let find = |kind: &str| parts.iter().find(|part| part["type"] == kind).unwrap();
    let circuit = json!({
        "version": 19,
        "parts": {
            "V1": source,
            "T1": ratio,
            "R1": from_catalog(find("resistor")),
            "GND1": from_catalog(find("ground")),
            "VM1": from_catalog(find("voltmeter")),
        },
        "nets": {
            "primary": ["V1.p", "T1.p1"],
            "secondary": ["T1.p2", "R1.p", "VM1.p"],
            "return": ["V1.n", "T1.n1", "T1.n2", "R1.n", "GND1.ref", "VM1.n"]
        },
        "layout": {},
        "simulation": {"timeStep_s": 1e-4, "stopTime_s": 0.02}
    });
    std::fs::write(folder.0.join("sine.litzsim"), circuit.to_string()).unwrap();
    let inspected = folder.run(&["inspect", "sine.litzsim", "--json"], true);
    assert_eq!(inspected["missingPins"], json!([]));
    let run = folder.run(&["run", "sine.litzsim", "sine.litzwave"], true);
    assert_eq!(
        run["channels"][1],
        json!({"name": "VM1_V", "unit": "V", "partPath": "VM1"})
    );

    let example = include_bytes!("../../../examples/clllc-current-loop.litzsim");
    std::fs::write(folder.0.join("clllc.litzsim"), example).unwrap();
    let inspected = folder.run(&["inspect", "clllc.litzsim", "--json"], true);
    assert_eq!(inspected["pinNets"]["PWM.gateB"], "B");
    assert_eq!(inspected["pinNets"]["QAh.g"], "B_switch");
    assert_eq!(inspected["resolvedPinNets"]["PWM.gateB"], "B");
    assert_eq!(inspected["resolvedPinNets"]["QAh.g"], "B");
    let selected = folder.run(
        &["inspect", "clllc.litzsim", "--json", "--only", "signalFlow"],
        true,
    );
    let flow = selected["signalFlow"].as_array().unwrap();
    assert!(flow.contains(&json!({"from":"PWM.gateB","to":["QAh.g"],"net":"B"})));
    assert!(flow.contains(&json!({"from":"CS.out","to":["AVG.in"],"net":"current"})));
    assert!(inspected.get("signalFlow").is_none());
}

#[test]
fn bundled_query_responses_match_their_selectable_fields() {
    let folder = TestDirectory::new("query-fields");
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let catalog: Vec<Value> =
        serde_json::from_str(include_str!("../../../examples/catalog.json")).unwrap();
    let mut paths: Vec<_> = catalog
        .iter()
        .map(|entry| examples.join(entry["file"].as_str().unwrap()))
        .collect();
    // Keep the original query coverage for circuits retired from the start screen.
    paths.extend([
        examples.join("clamp-buck.litzsim"),
        examples.join("buck-series-inductors.litzsim"),
        examples.join("boost-parallel-inductors.litzsim"),
    ]);
    let mut warned: Value =
        serde_json::from_str(include_str!("../../../examples/buck.litzsim")).unwrap();
    warned["parts"]["QueryLabel"] = json!({"type":"label","parameters":{"text":"Unpaired"}});
    let warned_path = folder.0.join("warning.litzsim");
    std::fs::write(&warned_path, warned.to_string()).unwrap();
    paths.push(warned_path);
    let nested = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../litzsim-core/tests/subcircuits/nested.litzsim");
    paths.push(nested.clone());
    paths.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v17/rc.litzsim"),
    );

    for command in ["inspect", "layout"] {
        let mut observed = std::collections::BTreeSet::new();
        for path in &paths {
            let args = [command, path.to_str().unwrap(), "--json"];
            let full = folder.run(&args, true);
            let fields: Vec<_> = full
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            observed.extend(fields.iter().map(|name| (*name).to_owned()));
            // Two disjoint projections exercise every default field and drop unselected fields.
            let (first, second) = fields.split_at(fields.len() / 2);
            for selected in [first, second] {
                let mut expected = full.clone();
                expected.as_object_mut().unwrap().retain(|field, _| {
                    matches!(
                        field.as_str(),
                        "ok" | "revision" | "simulationRevision" | "diskRevision"
                    ) || selected.contains(&field.as_str())
                });
                let projected = folder.run(
                    &[args[0], args[1], args[2], "--only", &selected.join(",")],
                    true,
                );
                assert_eq!(projected, expected, "{command} {path:?} {selected:?}");
            }
        }
        let sample = examples.join("buck.litzsim");
        let file = sample.to_str().unwrap();
        let without_warning =
            folder.run(&[command, file, "--json", "--only", "labelWarnings"], true);
        assert!(without_warning.get("labelWarnings").is_none());
        if command == "inspect" {
            let opt_in = folder.run(
                &[
                    command,
                    file,
                    "--json",
                    "--only",
                    "configuredRecordings,recordedMeasurements",
                ],
                true,
            );
            assert!(opt_in["configuredRecordings"].is_object());
            observed.insert("configuredRecordings".into());
            let current = &opt_in["recordedMeasurements"]["L1_A"];
            assert_eq!(current["quantity"], "current");
            assert_eq!(current["partPath"], "L1");
            observed.insert("recordedMeasurements".into());
            let opt_in = folder.run(&[command, file, "--json", "--only", "signalFlow"], true);
            assert!(opt_in["signalFlow"].is_array());
            observed.insert("signalFlow".into());
            let nested = nested.to_str().unwrap();
            let opt_in = folder.run(&[command, nested, "--json", "--only", "flat"], true);
            assert!(opt_in["flat"]["parts"].is_object());
            observed.insert("flat".into());
        }
        let error = folder.run(&[command, file, "--json", "--only", "__unknown__"], false);
        assert_eq!(
            error["error"]["validFields"],
            json!(observed),
            "{command} validFields must match the response fields"
        );
    }
}

#[test]
fn selecting_fields_preserves_edit_revisions_and_rejects_typos_before_writing() {
    let folder = TestDirectory::new("only");
    let file = "partial.litzsim";
    let path = folder.0.join(file);
    let partial = json!({
        "version": 19,
        "parts": {
            "REF": {"type":"constant","parameters":{"value":1}},
            "A": {"type":"gain","parameters":{"gain":1}},
            "B": {"type":"gain","parameters":{"gain":1}},
            "Undriven": {"type":"gain","parameters":{"gain":1}}
        },
        "nets": {"ref":["REF.out","B.in","A.in"]},
        "layout": {},
        "simulation": {"timeStep_s":1e-6,"stopTime_s":4e-6}
    });
    let before = partial.to_string();
    std::fs::write(&path, &before).unwrap();
    let selected = folder.run(
        &[
            "inspect",
            file,
            "--json",
            "--only",
            "signalFlow,missingPins",
        ],
        true,
    );
    assert_eq!(
        selected["signalFlow"],
        json!([
            {"from":"A.out","to":[],"net":null},
            {"from":"B.out","to":[],"net":null},
            {"from":"REF.out","to":["A.in","B.in"],"net":"ref"},
            {"from":"Undriven.out","to":[],"net":null}
        ])
    );
    assert!(
        selected["missingPins"]
            .as_array()
            .unwrap()
            .contains(&json!("Undriven.in"))
    );
    assert_eq!(selected.as_object().unwrap().len(), 6);
    assert_eq!(selected["simulationRevision"].as_str().unwrap().len(), 64);
    let revision = selected["revision"].as_str().unwrap();
    let geometry = folder.run(&["layout", file, "--json", "--only", "quality"], true);
    assert_eq!(geometry["revision"], revision);
    assert!(geometry["quality"].is_object());
    assert_eq!(geometry.as_object().unwrap().len(), 4);
    assert_eq!(
        geometry["simulationRevision"],
        selected["simulationRevision"]
    );

    std::fs::write(
        folder.0.join("ops.json"),
        r#"[{"op":"setParameter","id":"REF","key":"value","value":2}]"#,
    )
    .unwrap();
    let apply_args = ["apply", file, "--expect", revision, "--ops", "ops.json"];
    let apply = |field, ok| {
        let mut args = apply_args.to_vec();
        args.extend(["--only", field]);
        folder.run(&args, ok)
    };
    let rejected = apply("receipt,typo", false);
    assert!(
        rejected["error"]["validFields"]
            .as_array()
            .unwrap()
            .contains(&json!("receipt"))
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    let edited = apply("receipt", true);
    assert_eq!(edited.as_object().unwrap().len(), 5);
    assert_ne!(edited["simulationRevision"], selected["simulationRevision"]);
    assert_ne!(edited["revision"], revision);
    assert_eq!(edited["revision"], edited["receipt"]["afterRevision"]);
    let reopened = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(edited["diskRevision"], reopened["diskRevision"]);
    assert_eq!(edited["revision"], reopened["revision"]);
    assert_eq!(edited["simulationRevision"], reopened["simulationRevision"]);

    std::fs::write(&path, &before).unwrap();
    let full = folder.run(&apply_args, true);
    let fields = full.as_object().unwrap();
    let mut valid: Vec<_> = fields
        .keys()
        .map(String::as_str)
        .chain(["revision"])
        .collect();
    valid.sort_unstable();
    assert_eq!(rejected["error"]["validFields"], json!(valid));
    for field in fields.keys() {
        std::fs::write(&path, &before).unwrap();
        let mut expected = full.clone();
        expected.as_object_mut().unwrap().retain(|name, _| {
            matches!(name.as_str(), "ok" | "simulationRevision" | "diskRevision") || name == field
        });
        expected["revision"] = full["receipt"]["afterRevision"].clone();
        assert_eq!(apply(field, true), expected, "apply --only {field}");
    }
}

#[test]
fn help_leads_to_schema_examples_that_apply_to_saved_circuits() {
    let folder = TestDirectory::new("edit-help");
    for (args, usage, detail) in [
        (&["--help"][..], "Usage: litzsim [", "COMMAND --help"),
        (&["--help"], "Usage: litzsim [", "parts [TYPE]"),
        (
            &["batch", "--help"],
            "Usage: litzsim batch FILE --cases CASES.json [--expect REV]",
            "slopes",
        ),
        (
            &["schematic", "--help"],
            "Usage: litzsim schematic FILE OUT.svg [--in NAME] [--issues]",
            "warnings",
        ),
        (
            &["--help"],
            "Usage: litzsim [",
            "create request in litzsim serve --help",
        ),
        (
            &["--help"],
            "Usage: litzsim [",
            "take --in NAME to work inside definition NAME",
        ),
        (
            &["apply", "--help"],
            "Usage: litzsim apply",
            "Use createSubcircuit with ids and name",
        ),
        (
            &["import", "--help"],
            "Usage: litzsim import",
            "With --replace and no --from, read the recorded source",
        ),
        (
            &["serve", "--help"],
            "Usage: litzsim serve",
            r#"{"op":"create","file":"circuit.litzsim"}"#,
        ),
        (
            &["parts", "--help"],
            "Usage: litzsim parts [TYPE]",
            "litzsim parts sine",
        ),
        (
            &["apply", "--help"],
            "Usage: litzsim apply ",
            "apply --schema",
        ),
        (
            &["apply", "--help"],
            "Usage: litzsim apply ",
            "Add sin or cos with a radian input in and output out. Add atan2 with inputs y, x and output out in radians [-pi, pi].",
        ),
        (
            &["apply", "--help"],
            "Usage: litzsim apply ",
            "Circuit files are saved as version 37",
        ),
        (
            &["apply", "--help"],
            "Usage: litzsim apply ",
            "Add alphaBetaToDq or dqToAlphaBeta with theta in radians",
        ),
        (
            &["layout", "--help"],
            "Usage: litzsim layout FILE --json",
            "게이트 신호와 센서 출력",
        ),
        (
            &["status", "--help"],
            "Usage: litzsim status ",
            "A canceled run keeps writtenTime",
        ),
        (
            &["stop", "--help"],
            "Usage: litzsim stop ",
            "result.litzwave",
        ),
        (&["runs", "--help"], "Usage: litzsim runs ", "canceled runs"),
        (&["plot", "--help"], "Usage: litzsim plot ", "--channels"),
        (&["run", "--help"], "Usage: litzsim run ", "waveFile"),
        (
            &["measure", "--help"],
            "Usage: litzsim measure ",
            "WAVE_FILE|RUN_DIR",
        ),
    ] {
        let output = folder
            .command()
            .args(args)
            .current_dir(&folder.0)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let help = String::from_utf8(output.stdout).unwrap();
        assert!(help.starts_with(usage) && help.contains(detail), "{help}");
    }
    let response = folder.run(&["apply", "--schema"], true);
    let schema = &response["schema"];
    assert_eq!(schema["type"], "array");
    let variants = schema["$defs"]["Operation"]["oneOf"].as_array().unwrap();
    let cases = [
        (
            "buck.litzsim",
            include_str!("../../../examples/buck.litzsim"),
            "setParameter",
            &["op", "id", "key", "value"][..],
        ),
        (
            "rc.litzsim",
            include_str!("../../../examples/rc.litzsim"),
            "insertInBranch",
            &["op", "type", "terminals", "from", "to"],
        ),
        (
            "digital-pwm-buck.litzsim",
            include_str!("../../../examples/digital-pwm-buck.litzsim"),
            "createSubcircuit",
            &["op", "ids", "name"],
        ),
        (
            "meter-import.litzsim",
            include_str!("../../../examples/rc.litzsim"),
            "importSubcircuit",
            &["op", "bundle", "source"],
        ),
    ];
    for (file, document, op, required) in cases {
        let variant = variants
            .iter()
            .find(|item| item["properties"]["op"]["const"] == op)
            .unwrap();
        assert_eq!(variant["required"], json!(required));
        let example = schema["examples"]
            .as_array()
            .unwrap()
            .iter()
            .find(|batch| batch[0]["op"] == op)
            .unwrap();
        std::fs::write(folder.0.join(file), document).unwrap();
        std::fs::write(folder.0.join("ops.json"), example.to_string()).unwrap();
        let inspected = folder.run(&["inspect", file, "--json"], true);
        let applied = folder.run(
            &[
                "apply",
                file,
                "--expect",
                inspected["revision"].as_str().unwrap(),
                "--ops",
                "ops.json",
            ],
            true,
        );
        assert_ne!(
            applied["receipt"]["beforeRevision"],
            applied["receipt"]["afterRevision"]
        );
        let mut drawing = folder.run(&["layout", file, "--json"], true);
        drawing.as_object_mut().unwrap().remove("ok");
        assert_eq!(drawing, applied["layout"]);
        assert_eq!(
            drawing["quality"]["crossingCount"],
            json!(drawing["jumps"].as_array().unwrap().len())
        );
    }
    // Transfer function coefficients are number arrays in the schema
    // example, in the edited file and in inspect.
    let example = schema["examples"]
        .as_array()
        .unwrap()
        .iter()
        .find(|batch| {
            batch
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["value"].is_array())
        })
        .unwrap();
    let file = "buck-transfer-function.litzsim";
    std::fs::write(
        folder.0.join(file),
        include_str!("../../../examples/buck-transfer-function.litzsim"),
    )
    .unwrap();
    std::fs::write(folder.0.join("ops.json"), example.to_string()).unwrap();
    let inspected = folder.run(&["inspect", file, "--json"], true);
    folder.run(
        &[
            "apply",
            file,
            "--expect",
            inspected["revision"].as_str().unwrap(),
            "--ops",
            "ops.json",
        ],
        true,
    );
    let inspected = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(
        inspected["document"]["parts"]["TF1"]["parameters"],
        json!({"numerator": [1.0, 0.0], "denominator": [1.0, 0.0, 98696.044]})
    );
    // The NOT example inverts the synchronous buck's PWM for its low side.
    let example = schema["examples"]
        .as_array()
        .unwrap()
        .iter()
        .find(|batch| batch[0]["op"] == "add" && batch[0]["type"] == "not")
        .unwrap();
    let file = "synchronous-buck.litzsim";
    std::fs::write(
        folder.0.join(file),
        include_str!("../../../examples/synchronous-buck.litzsim"),
    )
    .unwrap();
    std::fs::write(folder.0.join("ops.json"), example.to_string()).unwrap();
    let inspected = folder.run(&["inspect", file, "--json"], true);
    folder.run(
        &[
            "apply",
            file,
            "--expect",
            inspected["revision"].as_str().unwrap(),
            "--ops",
            "ops.json",
        ],
        true,
    );
    let inspected = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(inspected["document"]["parts"]["NOT1"]["type"], "not");
    let pin_nets = &inspected["pinNets"];
    assert_eq!(pin_nets["NOT1.in"], pin_nets["Q1.g"]);
    assert_eq!(pin_nets["NOT1.out"], pin_nets["Q2.g"]);

    let example = schema["examples"]
        .as_array()
        .unwrap()
        .iter()
        .find(|batch| batch[0]["op"] == "add" && batch[0]["type"] == "sin")
        .unwrap();
    let file = "trig.litzsim";
    std::fs::write(
        folder.0.join(file),
        litzsim_core::circuit::Document::new().to_bytes(),
    )
    .unwrap();
    std::fs::write(folder.0.join("ops.json"), example.to_string()).unwrap();
    let before = folder.run(&["inspect", file, "--json"], true);
    let applied = folder.run(
        &[
            "apply",
            file,
            "--expect",
            before["revision"].as_str().unwrap(),
            "--ops",
            "ops.json",
        ],
        true,
    );
    let reopened = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(reopened["revision"], applied["receipt"]["afterRevision"]);
    assert_eq!(reopened["document"]["version"], 37);
    for (id, kind) in [("SIN1", "sin"), ("COS1", "cos"), ("ATAN21", "atan2")] {
        assert_eq!(reopened["document"]["parts"][id]["type"], kind);
        assert_eq!(reopened["document"]["parts"][id]["parameters"], json!({}));
    }
    let nets = &reopened["pinNets"];
    assert!(nets["SIN1.out"].is_string() && nets["COS1.out"].is_string());
    assert_eq!(nets["SIN1.out"], nets["ATAN21.y"]);
    assert_eq!(nets["COS1.out"], nets["ATAN21.x"]);
    assert_ne!(nets["ATAN21.y"], nets["ATAN21.x"]);
}

#[test]
fn clarke_park_applies_saves_and_reopens_with_dynamic_zero_pins() {
    let folder = TestDirectory::new("clarke-park");
    let file = "transform.litzsim";
    std::fs::write(
        folder.0.join(file),
        litzsim_core::circuit::Document::new().to_bytes(),
    )
    .unwrap();
    let initial = folder.run(&["inspect", file, "--json"], true);
    let apply_ops = |revision: &Value, ops: Value, ok| {
        std::fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
        folder.run(
            &[
                "apply",
                file,
                "--expect",
                revision.as_str().unwrap(),
                "--ops",
                "ops.json",
            ],
            ok,
        )
    };
    let first = apply_ops(
        &initial["revision"],
        json!([
            {"op":"add","type":"abcToAlphaBeta","grid":[0,0]},
            {"op":"add","type":"alphaBetaToAbc","grid":[6,0]},
            {"op":"add","type":"alphaBetaToDq","grid":[0,6]},
            {"op":"add","type":"dqToAlphaBeta","grid":[6,6]},
            {"op":"setParameter","id":"ABC2AB1","key":"zeroSequence","value":"on"},
            {"op":"setParameter","id":"AB2ABC1","key":"zeroSequence","value":"on"},
            {"op":"setParameter","id":"AB2DQ1","key":"alignment","value":"sin"},
            {"op":"connect","a":"ABC2AB1.zero","b":"AB2ABC1.zero"}
        ]),
        true,
    );
    let reopened = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(reopened["revision"], first["receipt"]["afterRevision"]);
    assert_eq!(reopened["document"]["version"], 37);
    assert_eq!(
        reopened["document"]["parts"]["AB2DQ1"]["parameters"]["alignment"],
        "sin"
    );
    assert_eq!(
        reopened["document"]["parts"]["DQ2AB1"]["parameters"]["alignment"],
        "cos"
    );
    assert!(reopened["pinNets"]["ABC2AB1.zero"].is_string());
    assert_eq!(
        reopened["pinNets"]["ABC2AB1.zero"],
        reopened["pinNets"]["AB2ABC1.zero"]
    );
    let disable = json!({"op":"setParameter","id":"ABC2AB1","key":"zeroSequence","value":"off"});
    let rejected = apply_ops(&reopened["revision"], json!([disable]), false);
    assert!(
        rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Disconnect ABC2AB1.zero")
    );
    let last = apply_ops(
        &reopened["revision"],
        json!([
            {"op":"disconnect", "pin":"ABC2AB1.zero"},
            {"op":"disconnect", "pin":"AB2ABC1.zero"},
            disable,
            {"op":"setParameter","id":"AB2ABC1","key":"zeroSequence","value":"off"}
        ]),
        true,
    );
    let reopened = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(reopened["revision"], last["receipt"]["afterRevision"]);
    assert!(reopened["pinPositions"].get("ABC2AB1.zero").is_none());
    assert!(reopened["pinPositions"].get("AB2ABC1.zero").is_none());
}

#[test]
fn probe_requires_ground_before_run_admission_and_reports_an_unconnected_pin() {
    let directory = TestDirectory::new("probe-diagnostics");
    let file = directory.0.join("probe.litzsim");
    let mut circuit: Value =
        serde_json::from_str(include_str!("../../../examples/buck-probe.litzsim")).unwrap();
    circuit["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "VP1.p");
    std::fs::write(&file, serde_json::to_vec(&circuit).unwrap()).unwrap();
    let detached = directory.run(&["run", "probe.litzsim", "probe.litzwave"], false);
    assert_eq!(detached["error"]["code"], "invalidCircuit");
    assert_eq!(detached["error"]["targetId"], "VP1.p");
    assert_eq!(detached["error"]["message"], "Unconnected pins: VP1.p");
    assert_eq!(detached["error"]["reason"], "unconnectedTerminal");
    assert_eq!(detached["error"]["relatedIds"], json!(["VP1.p"]));

    circuit["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .push(json!("VP1.p"));
    circuit["parts"].as_object_mut().unwrap().remove("GND");
    circuit["layout"].as_object_mut().unwrap().remove("GND");
    circuit["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "GND.ref");
    std::fs::write(&file, serde_json::to_vec(&circuit).unwrap()).unwrap();
    let foreground = directory.run(&["run", "probe.litzsim", "probe.litzwave"], false);
    let background = directory.run(&["start", "probe.litzsim"], false);
    assert_eq!(foreground["error"], background["error"]);
    assert_eq!(background["error"]["code"], "invalidCircuit");
    assert_eq!(background["error"]["targetId"], "VP1");
    assert!(
        background["error"]["message"]
            .as_str()
            .unwrap()
            .contains("VP1")
    );
    assert!(!directory.0.join("probe.litzwave").exists());
    assert!(!directory.0.join("runs").exists());

    let definition = directory.run(&["parts", "voltageProbe"], true);
    let part = &definition["part"];
    assert!(part["alwaysRecorded"].is_null());
    assert!(part["measurement"].is_null());
    let cases = &part["recordingCases"];
    assert_eq!(
        cases["electrical"],
        json!({"quantity":"voltage","channel":"<ID>_V","unit":"V"})
    );
    let mut circuit = json!({
        "version": 19,
        "parts": {
            "K": {"type":"constant","parameters":{"value":3}},
            "L1": {"type":"label","parameters":{"text":"signal"}},
            "L2": {"type":"label","parameters":{"text":"signal"}},
            "P": {"type":"voltageProbe","parameters":{}}
        },
        "nets": {"source":["K.out","L1.p"],"destination":["L2.p","P.p"]},
        "layout": {},
        "simulation": {"timeStep_s":1e-6,"stopTime_s":4e-6}
    });
    let save =
        |circuit: &Value| std::fs::write(&file, serde_json::to_vec(circuit).unwrap()).unwrap();
    save(&circuit);
    let inspected = directory.run(&["inspect", "probe.litzsim", "--json"], true);
    assert_eq!(inspected["measurements"]["P"]["quantity"], "output");
    let run = directory.run(&["run", "probe.litzsim", "signal.litzwave"], true);
    let signal_channel = json!({
        "name": cases["signal"]["channel"].as_str().unwrap().replace("<ID>", "P"),
        "unit": cases["signal"]["defaultUnit"]
    });
    assert_eq!(signal_channel, json!({"name":"P","unit":"1"}));
    assert_eq!(
        run["channels"][1],
        json!({"name":signal_channel["name"], "unit":signal_channel["unit"], "partPath":"P"})
    );
    let measured = directory.run(
        &[
            "measure",
            "signal.litzwave",
            "--channel",
            "P",
            "--from",
            "0",
            "--to",
            "4e-6",
        ],
        true,
    );
    assert_eq!(measured["channels"][0]["average"], 3.0);
    std::fs::write(
        directory.0.join("probe-ops.json"),
        br#"[{"op":"setRecording","id":"P","quantity":"output","enabled":true}]"#,
    )
    .unwrap();
    let rejected = directory.run(
        &[
            "apply",
            "probe.litzsim",
            "--expect",
            inspected["revision"].as_str().unwrap(),
            "--ops",
            "probe-ops.json",
        ],
        false,
    );
    assert_eq!(rejected["error"]["alwaysRecorded"], "output");
    assert_eq!(rejected["error"]["alwaysRecordedChannel"], signal_channel);

    circuit["parts"]["P"]["record"] = json!({"output":true});
    save(&circuit);
    let invalid = directory.run(&["inspect", "probe.litzsim", "--json"], false);
    assert_eq!(invalid["error"]["alwaysRecorded"], "output");
    assert_eq!(invalid["error"]["alwaysRecordedChannel"], signal_channel);
    circuit["nets"]["source"][0] = json!("K.invalid");
    save(&circuit);
    let invalid = directory.run(&["inspect", "probe.litzsim", "--json"], false);
    assert_eq!(
        invalid["error"]["message"],
        "part does not support waveform recording"
    );
    assert!(invalid["error"]["alwaysRecorded"].is_null());

    circuit["parts"]["P"]
        .as_object_mut()
        .unwrap()
        .remove("record");
    circuit["parts"]["A"] = json!({"type":"atan2","parameters":{}});
    circuit["nets"]["source"][0] = json!("A.out");
    circuit["nets"]["inputs"] = json!(["K.out", "A.x", "A.y"]);
    save(&circuit);
    let run = directory.run(&["run", "probe.litzsim", "angle.litzwave"], true);
    assert_eq!(
        run["channels"][1],
        json!({"name":"P","unit":"rad","partPath":"P"})
    );
    assert_eq!(
        run["channels"][1]["unit"],
        cases["signal"]["unitsByDriver"]["atan2.out"]
    );
    circuit["parts"]["P"]["record"] = json!({"output":true});
    save(&circuit);
    let invalid = directory.run(&["inspect", "probe.litzsim", "--json"], false);
    assert_eq!(
        invalid["error"]["alwaysRecordedChannel"],
        json!({"name":"P","unit":"rad"})
    );
}

#[test]
fn schematic_replaces_complete_svg_and_preserves_previous_export_on_failure() {
    use std::fs;
    let folder = TestDirectory::new("schematic");
    let file = "drawing.litzsim";
    let out = "figure.svg";
    let path = folder.0.join(out);
    let save = |c: &Value| fs::write(folder.0.join(file), c.to_string()).unwrap();
    let mut c = json!({
        "version": 21, "simulation":{"timeStep_s":1e-5,"stopTime_s":0.005},
        "parts": {}, "nets": {}, "layout": {}
    });
    save(&c);
    fs::write(&path, "old").unwrap();
    for bad in ["figure", "figure.png", "figure.SVG", "figure.svg.bak"] {
        let error = folder.run(&["schematic", file, bad], false);
        assert_eq!(error["error"]["code"], "invalidRequest");
        let message = error["error"]["message"].as_str().unwrap();
        assert!(message.contains("figure.svg"), "{message}");
    }
    let empty = folder.run(&["schematic", file, out], false);
    assert_eq!(empty["error"]["code"], "emptyCircuit");
    assert_eq!(fs::read_to_string(&path).unwrap(), "old");

    c["parts"] = json!({
        "T":{"type":"label","parameters":{"text":"전류 <script>&\"'"}},
        "S":{"type":"sin","parameters":{},"state":"bypassed"},
        "G":{"type":"ground","parameters":{},"state":"disabled"},
        "C":{"type":"capacitor","parameters":{"capacitance_F":2.2e-5,"initialVoltage_V":0.0}}
    });
    c["layout"] = json!({"S":{"x":-2,"y":0,"rotation":90,"mirror":"vertical"},
                         "T":{"x":2,"y":0},"G":{"x":-2,"y":0},"C":{"x":8,"y":0}});
    save(&c);
    let result = folder.run(&["schematic", file, out], true);
    let svg = fs::read_to_string(&path).unwrap();
    assert_eq!(result["file"], out);
    assert_eq!(result["bytes"], svg.len());
    assert!(svg.contains(&format!(
        r#"width="{}" height="{}""#,
        result["width"], result["height"]
    )));
    let layout = folder.run(&["layout", file, "--json"], true);
    let mut warnings = layout["labelWarnings"].as_array().unwrap().clone();
    warnings.extend_from_slice(layout["issues"].as_array().unwrap());
    assert_eq!(result["warnings"], json!(warnings));
    assert!(svg.contains("전류 &lt;script&gt;&amp;&quot;&apos;"));
    assert!(!svg.contains("<script") && !svg.contains("href="));
    // The picture carries the font the boxes were measured with, ahead of the installed ones.
    assert!(svg.contains(r#"font-family="'LitzSim Schematic Sans', 'Pretendard Variable', "#));
    assert!(svg.contains(
        r#"@font-face{font-family:"LitzSim Schematic Sans";font-weight:400 700;src:url("data:font/woff2;base64,d09GMg"#
    ));
    // No text is stretched or squeezed into its box, and a name and its value beside a part
    // start from the same edge.
    assert!(!svg.contains("textLength") && !svg.contains("lengthAdjust"));
    let start = |text: &str| {
        let end = format!(r#" text-anchor="start">{text}</text>"#);
        let line = svg.lines().find(|line| line.ends_with(&end)).unwrap();
        line.split('"').nth(1).unwrap().to_owned()
    };
    assert_eq!(start("C"), start("22 µF"));
    assert!(svg.contains(r#"stroke-dasharray="4 3""#) && svg.contains(r#"r="4.5""#));
    let boxes = r#"stroke-dasharray="3 3""#;
    assert!(!svg.contains(boxes));
    let marked = folder.run(&["schematic", file, out, "--issues"], true);
    assert_eq!(marked["warnings"], result["warnings"]);
    let marked_svg = fs::read_to_string(&path).unwrap();
    assert!(marked_svg.contains(boxes));
    folder.run(&["schematic", file, out, "--in", "Missing"], false);
    assert_eq!(fs::read_to_string(&path).unwrap(), marked_svg);

    // Fail the rename after staging. No partial output or orphan sibling may remain.
    fs::create_dir(folder.0.join("blocked.svg")).unwrap();
    let error = folder.run(&["schematic", file, "blocked.svg"], false);
    assert_eq!(error["error"]["code"], "ioError");
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 3);
}

#[test]
fn run_publishes_ordered_original_rows_and_rejects_invalid_circuits() {
    use litzsim_core::{circuit::Document, solver, waves};

    let directory = TestDirectory::new("run");
    let rc = include_bytes!("../../../examples/rc.litzsim");
    std::fs::write(directory.0.join("rc.litzsim"), rc).unwrap();
    for name in ["rc.wave", "rc", "rc.LITZWAVE", "rc.litzwave.bak"] {
        let rejected = directory.run(&["run", "rc.litzsim", name], false);
        assert_eq!(rejected["error"]["code"], "invalidRequest");
        let message = rejected["error"]["message"].as_str().unwrap();
        assert!(message.contains("rc.litzwave"), "{message}");
        assert_eq!(std::fs::read_dir(&directory.0).unwrap().count(), 1);
    }
    let summary = directory.run(&["run", "rc.litzsim", "rc.litzwave"], true);
    let out = directory.0.join("rc.litzwave");
    let wave = waves::read(&out).unwrap();
    let expected = solver::simulate(&Document::from_bytes(rc).unwrap(), || false).unwrap();
    assert_eq!(summary["rows"], 501);
    assert_eq!(summary["stopTime_s"], 0.005);
    assert_eq!(
        summary["integrationStep"],
        json!({"requested_s":1e-5,"applied_s":1e-5})
    );
    let mut analog: Value = serde_json::from_slice(include_bytes!(
        "../../../examples/buck-analog-open-loop.litzsim"
    ))
    .unwrap();
    analog["simulation"]["timeStep_s"] = json!(2.5e-6);
    analog["simulation"]["stopTime_s"] = json!(20e-6);
    std::fs::write(directory.0.join("analog.litzsim"), analog.to_string()).unwrap();
    let run = directory.run(&["run", "analog.litzsim", "analog.litzwave"], true);
    let start = directory.run(&["start", "analog.litzsim"], true);
    let status = directory.run(&["status", start["runDirectory"].as_str().unwrap()], true);
    assert_eq!(run["integrationStep"], status["integrationStep"]);
    assert_eq!(run["integrationStep"]["applied_s"], json!(2.5e-6 / 3.0));
    assert_eq!(run["integrationStep"]["requested_s"], json!(2.5e-6));
    assert_eq!(run["integrationStep"]["limitingPartId"], "CAR1");
    assert_eq!(run["integrationStep"]["limitingFrequency_Hz"], 100_000.0);
    assert!(
        run["integrationStep"]["reason"]
            .as_str()
            .unwrap()
            .contains("10")
    );
    assert_eq!(summary["warnings"], json!([]));
    assert_eq!(
        summary["channels"],
        json!([{"name":"time","unit":"s"},{"name":"VC_V","unit":"V","partPath":"VC"}])
    );
    assert_eq!(wave.channels(), expected.channels());
    assert!(wave.rows().eq(expected.rows()));

    let bytes = std::fs::read(&out).unwrap();
    directory.run(&["run", "rc.litzsim", "rc.litzwave"], false);
    assert_eq!(std::fs::read(&out).unwrap(), bytes);
    let truncated = directory.0.join("truncated.litzwave");
    std::fs::write(&truncated, &bytes[..bytes.len() - 1]).unwrap();
    assert!(waves::read(&truncated).is_err());

    let mut broken: Value = serde_json::from_slice(rc).unwrap();
    broken["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "VC.p");
    std::fs::write(
        directory.0.join("broken.litzsim"),
        serde_json::to_vec(&broken).unwrap(),
    )
    .unwrap();
    let missing = directory.run(&["run", "broken.litzsim", "missing.litzwave"], false);
    assert_eq!(missing["error"]["targetId"], "VC.p");
    assert!(!directory.0.join("missing.litzwave").exists());

    broken["parts"]["R1"]["type"] = json!("sink");
    std::fs::write(
        directory.0.join("broken.litzsim"),
        serde_json::to_vec(&broken).unwrap(),
    )
    .unwrap();
    let unsupported = directory.run(&["run", "broken.litzsim", "unsupported.litzwave"], false);
    assert_eq!(unsupported["error"]["targetId"], "R1");
    assert!(
        unsupported["error"]["message"]
            .as_str()
            .unwrap()
            .contains("sink")
    );
    assert!(!directory.0.join("unsupported.litzwave").exists());

    let pfc = include_bytes!("../../../tests/fixtures/archived-pfc-v1.litzsim");
    std::fs::write(directory.0.join("pfc.litzsim"), pfc).unwrap();
    let unsupported = directory.run(&["run", "pfc.litzsim", "pfc.litzwave"], false);
    assert_eq!(unsupported["error"]["code"], "invalidCircuit");
    assert!(
        unsupported["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unsupported circuit version: 1")
    );
    assert!(!directory.0.join("pfc.litzwave").exists());
    terminal(
        &directory,
        start["runDirectory"].as_str().unwrap(),
        "completed",
    );
}

#[test]
fn inrush_warning_is_shared_by_run_and_status() {
    let folder = TestDirectory::new("inrush");
    let mut rc: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    rc["parts"].as_object_mut().unwrap().remove("R1");
    rc["layout"].as_object_mut().unwrap().remove("R1");
    rc["nets"].as_object_mut().unwrap().remove("input");
    rc["nets"]["output"] = json!(["V1.p", "C1.p", "VC.p"]);
    rc["simulation"] = json!({"timeStep_s": 1e-6, "stopTime_s": 5e-6});
    std::fs::write(folder.0.join("inrush.litzsim"), rc.to_string()).unwrap();

    let summary = folder.run(&["run", "inrush.litzsim", "inrush.litzwave"], true);
    let warning = &summary["warnings"][0];
    assert_eq!(summary["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(warning["code"], "inrushTimeStep");
    assert_eq!(warning["partIds"], json!(["C1", "V1"]));
    assert_eq!(warning["timeConstant_s"], 1e-12);
    assert_eq!(warning["timeStep_s"], 1e-6);
    let started = folder.run(&["start", "inrush.litzsim"], true);
    let run = started["runDirectory"].as_str().unwrap();
    let status = terminal(&folder, run, "completed");
    assert_eq!(status["warnings"], summary["warnings"]);

    rc["parts"]["R1"] = json!({"type": "resistor", "parameters": {"resistance_ohm": 0.02}});
    rc["parts"]["C1"]["parameters"]["esr_ohm"] = json!(0.01);
    rc["parts"]["V1"]["parameters"]["internalResistance_ohm"] = json!(0.03);
    rc["nets"]["input"] = json!(["V1.p", "R1.p"]);
    rc["nets"]["output"] = json!(["R1.n", "C1.p", "VC.p"]);
    std::fs::write(folder.0.join("inrush.litzsim"), rc.to_string()).unwrap();
    let series = folder.run(&["run", "inrush.litzsim", "series.litzwave"], true);
    let warning = &series["warnings"][0];
    assert_eq!(series["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(warning["partIds"], json!(["C1", "R1", "V1"]));
    assert!((warning["timeConstant_s"].as_f64().unwrap() - 6e-8).abs() < 1e-21);
}

#[test]
fn comparator_chatter_is_reported_while_running_and_kept_after_stop() {
    let folder = TestDirectory::new("chatter");
    std::fs::write(
        folder.0.join("chatter.litzsim"),
        include_bytes!("../../../tests/fixtures/comparator-chatter.litzsim"),
    )
    .unwrap();
    let started = folder.run(&["start", "chatter.litzsim"], true);
    let run = started["runDirectory"].as_str().unwrap();
    let since = std::time::Instant::now();
    let live = loop {
        let status = folder.run(&["status", run], true);
        assert_eq!(status["state"], "running", "{status}");
        if status["warnings"] != json!([]) {
            break status;
        }
        assert!(since.elapsed() < SOLVER_WAIT_TIMEOUT, "{status}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(live["warnings"].as_array().unwrap().len(), 1, "{live}");
    assert_eq!(live["warnings"][0]["code"], "comparatorChatter");
    assert_eq!(live["warnings"][0]["partIds"], json!(["CMP"]));
    folder.run(&["stop", run], true);
    let stopped = terminal(&folder, run, "canceled");
    assert_eq!(stopped["warnings"], live["warnings"]);
}

/// The solver of a branch does not repeat what the shared interval reported.
/// Each branch must show it while the interval runs, after it, once stopped
/// and once completed.
#[test]
fn batch_branches_keep_the_chatter_warning_of_their_common_interval() {
    let folder = TestDirectory::new("chatter-branch");
    let mut buck: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/comparator-chatter.litzsim"
    ))
    .unwrap();
    let chatter = |status: &Value| {
        let warnings = status["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1, "{status}");
        assert_eq!(warnings[0]["code"], "comparatorChatter");
        assert_eq!(warnings[0]["partIds"], json!(["CMP"]));
    };
    // The warning comes at 6.98 us. The first case stops within the interval.
    for (name, common, stop, end) in [
        ("common", 20e-6, 1e-3, "canceled"),
        ("branch", 7e-6, 1e-3, "canceled"),
        ("complete", 7e-6, 7.1e-6, "completed"),
    ] {
        let file = format!("{name}.litzsim");
        buck["simulation"]["stopTime_s"] = json!(stop);
        std::fs::write(folder.0.join(&file), buck.to_string()).unwrap();
        let cases = json!({
            "version": 1, "commonUntil_s": common,
            "targets": {"r": {"op": "setParameter", "id": "R1", "key": "resistance_ohm"}},
            "cases": [{"caseId": "same", "values": {"r": 10}}, {"caseId": "heavy", "values": {"r": 8}}],
            "measures": [{"id": "i", "channel": "L1_A", "stat": "average", "from_s": common, "to_s": stop}]
        });
        std::fs::write(folder.0.join("cases.json"), cases.to_string()).unwrap();
        let batch = folder
            .command()
            .args(["batch", &file, "--cases", "cases.json", "--jobs", "2"])
            .current_dir(&folder.0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        if end == "canceled" {
            let since = std::time::Instant::now();
            let reached = if name == "common" { 0. } else { common };
            let runs = loop {
                let runs = folder.run(&["runs", &file], true)["runs"].clone();
                let ready = |run: &Value| {
                    let time = run["simulatedTime"].as_f64().unwrap();
                    time > reached && (name == "branch" || run["warnings"] != json!([]))
                };
                if runs.as_array().unwrap().iter().filter(|r| ready(r)).count() == 2 {
                    break runs;
                }
                assert!(since.elapsed() < SOLVER_WAIT_TIMEOUT, "{name}: {runs}");
                std::thread::sleep(std::time::Duration::from_millis(20));
            };
            for run in runs.as_array().unwrap() {
                assert_eq!(run["state"], "running", "{run}");
                assert!(name != "common" || run["simulatedTime"].as_f64().unwrap() < common);
                chatter(run);
            }
            for run in runs.as_array().unwrap() {
                let path = folder
                    .0
                    .join("runs")
                    .join(name)
                    .join(run["runId"].as_str().unwrap());
                folder.run(&["stop", path.to_str().unwrap()], true);
            }
        }
        let output = batch.wait_with_output().unwrap();
        let table: Value = serde_json::from_slice(&output.stdout).unwrap();
        for row in table["rows"].as_array().unwrap() {
            assert_eq!(row["status"], end, "{name}: {row}");
            chatter(row);
            chatter(&terminal(
                &folder,
                row["runDirectory"].as_str().unwrap(),
                end,
            ));
        }
    }
}

#[test]
fn source_period_warning_matches_inspection_and_background_run() {
    let folder = TestDirectory::new("source-period");
    let file = "rectifier.litzsim";
    let mut c: Value =
        serde_json::from_str(include_str!("../../../examples/half-wave.litzsim")).unwrap();
    c["parts"]["C"]["parameters"]["esr_ohm"] = json!(0);
    c["simulation"] = json!({"timeStep_s":0.02,"stopTime_s":0.02});
    std::fs::write(folder.0.join(file), c.to_string()).unwrap();
    let run = folder.run(&["run", file, "coarse.litzwave"], true);
    let start = folder.run(&["start", file], true);
    let status = terminal(
        &folder,
        start["runDirectory"].as_str().unwrap(),
        "completed",
    );
    assert_eq!(run["warnings"], status["warnings"]);
    let w = &run["warnings"][0];
    assert_eq!(w["code"], "coarseTimeStep");
    assert_eq!(w["basis"], "source");
    assert_eq!(w["partIds"], json!(["S"]));
    assert_eq!(w["recommendedStep_s"], 200e-6);
    let inspect = folder.run(&["inspect", file, "--json", "--only", "stepGuidance"], true);
    let g = &inspect["stepGuidance"];
    for key in [
        "basis",
        "partIds",
        "frequency_Hz",
        "recommendedStep_s",
        "timeStep_s",
    ] {
        assert_eq!(w[key], g[key]);
    }
    c["simulation"]["timeStep_s"] = g["applyStep_s"].clone();
    std::fs::write(folder.0.join(file), c.to_string()).unwrap();
    assert_eq!(
        folder.run(&["run", file, "fine.litzwave"], true)["warnings"],
        json!([])
    );
}

#[test]
fn completed_run_reports_solver_warning_and_step() {
    let folder = TestDirectory::new("solver-warning");
    let file = "current-source.litzsim";
    let circuit = json!({
        "version": 19,
        "simulation": {"timeStep_s": 0.0001, "stopTime_s": 0.001},
        "parts": {
            "PWM1": {"type": "pwm", "parameters": {"frequency_Hz": 2000, "duty": 0.7}},
            "I1": {"type": "signalCurrent", "parameters": {"gain": 0.4}},
            "A1": {"type": "ammeter", "parameters": {}},
            "L1": {"type": "inductor", "parameters": {"inductance_H": 0.001, "initialCurrent_A": 0},
                "record": {"voltage": true, "current": true}},
            "GND": {"type": "ground", "parameters": {}}
        },
        "nets": {
            "command": ["PWM1.out", "I1.in"],
            "output": ["I1.n", "A1.p"],
            "meter": ["A1.n", "L1.p"],
            "ref": ["I1.p", "L1.n", "GND.ref"]
        },
        "layout": {}
    });
    std::fs::write(folder.0.join(file), circuit.to_string()).unwrap();

    let foreground = folder.run(&["run", file, "current-source.litzwave"], true);
    let started = folder.run(&["start", file], true);
    let status = terminal(
        &folder,
        started["runDirectory"].as_str().unwrap(),
        "completed",
    );
    assert_eq!(foreground["warnings"].as_array().unwrap().len(), 2);
    assert_eq!(foreground["warnings"][0]["code"], "sourceStorageConflict");
    let coarse = &foreground["warnings"][1];
    assert_eq!(coarse["code"], "coarseTimeStep");
    assert_eq!(coarse["partIds"], json!(["PWM1"]));
    assert_eq!(coarse["frequency_Hz"], 2000.0);
    assert_eq!(coarse["recommendedStep_s"], 25e-6);
    assert_eq!(coarse["timeStep_s"], 100e-6);
    assert!(coarse.get("timeConstant_s").is_none());
    let inspected = folder.run(&["inspect", file, "--json", "--only", "stepGuidance"], true);
    let guidance = &inspected["stepGuidance"];
    for key in ["partIds", "frequency_Hz", "recommendedStep_s", "timeStep_s"] {
        assert_eq!(guidance[key], coarse[key], "{key}");
    }
    assert_eq!(guidance["coarse"], true);
    assert_eq!(guidance["applyStep_s"], coarse["recommendedStep_s"]);
    assert_eq!(status["warnings"], foreground["warnings"]);
    assert_eq!(foreground["integrationStep"]["applied_s"], 0.0001);
    assert_eq!(status["integrationStep"], foreground["integrationStep"]);
    let listed = folder.run(&["runs", file], true);
    let entry = &listed["runs"][0];
    assert_eq!(entry["runId"], status["runId"]);
    for field in ["warnings", "integrationStep"] {
        assert_eq!(entry[field], status[field], "{field}");
    }
}

#[test]
fn inactive_block_reports_each_output_consumer() {
    let folder = TestDirectory::new("inactive-outputs");
    let pi =
        json!({"type":"pi","parameters":{"initialIntegral":0,"ki":1,"kp":1,"max":10,"min":-10}});
    let mut source = json!({
        "version":36,
        "subcircuits":{"Box":{
            "parts":{
                "U":{"type":"constant","parameters":{"value":1}},
                "V":{"type":"constant","parameters":{"value":2}},
                "a":{"type":"outputPort","parameters":{"side":"right"}},
                "b":{"type":"outputPort","parameters":{"side":"right"}}
            },
            "nets":{"a":["U.out","a.p"],"b":["V.out","b.p"]},
            "layout":{"U":{"x":0,"y":0},"V":{"x":0,"y":10},"a":{"x":4,"y":0},"b":{"x":4,"y":10}}
        }},
        "parts":{"PI":pi,"PJ":pi,"X1":{"type":"subcircuit","definition":"Box","parameters":{}}},
        "nets":{"a":["PI.in","X1.a"],"b":["PJ.in","X1.b"]},
        "layout":{"PI":{"x":15,"y":0},"PJ":{"x":15,"y":10},"X1":{"x":0,"y":5}},
        "simulation":{"timeStep_s":1e-6,"stopTime_s":0.04}
    });
    let layout = |source: &Value, ok| {
        std::fs::write(folder.0.join("case.litzsim"), source.to_string()).unwrap();
        folder.run(
            &[
                "layout",
                "case.litzsim",
                "--json",
                "--only",
                "inheritedClocks",
            ],
            ok,
        )
    };
    let clocks = |source: &Value| layout(source, true)["inheritedClocks"].clone();
    let active = clocks(&source);
    source["parts"]["X1"]["state"] = json!("disabled");
    let expected = |driver: &str| {
        json!({
            "PI":{"state":"inactiveDriver","driver":driver,"pin":"PI.in"},
            "PJ":{"state":"inactiveDriver","driver":driver,"pin":"PJ.in"}
        })
    };
    for id in ["PI", "PJ"] {
        assert_eq!(active[id]["state"], "continuous");
    }
    assert_eq!(clocks(&source), expected("X1"));

    let mut fan = source.clone();
    fan["nets"] = json!({"a":["X1.a","PI.in","PJ.in"]});
    assert_eq!(clocks(&fan), expected("X1"));

    let mut nested = source.clone();
    let ports = &source["subcircuits"]["Box"]["parts"];
    nested["subcircuits"]["Outer"] = json!({
        "parts":{"Inner":source["parts"]["X1"],"a":ports["a"],"b":ports["b"]},
        "nets":{"a":["Inner.a","a.p"],"b":["Inner.b","b.p"]},
        "layout":{"Inner":{"x":0,"y":0},"a":{"x":5,"y":0},"b":{"x":5,"y":10}}
    });
    nested["parts"]["X1"] = json!({"type":"subcircuit","definition":"Outer","parameters":{}});
    assert_eq!(clocks(&nested), expected("X1/Inner"));

    // Only single-output signal blocks can pass through. Put one on each output.
    source["parts"]["X1"]["state"] = json!("bypassed");
    assert_eq!(
        layout(&source, false)["error"]["reason"],
        "unsupportedBypass"
    );
    source["parts"]["X1"]
        .as_object_mut()
        .unwrap()
        .remove("state");
    for id in ["U", "V"] {
        source["subcircuits"]["Box"]["parts"][id] =
            json!({"type":"gain","parameters":{"gain":1},"state":"bypassed"});
    }
    let mut hints = json!({
        "PI":{"state":"inactiveDriver","driver":"X1/U","pin":"PI.in","bypassed":true},
        "PJ":{"state":"inactiveDriver","driver":"X1/V","pin":"PJ.in","bypassed":true}
    });
    assert_eq!(clocks(&source), hints);

    // Z and U share a net only after bypass joins U.in to U.out. Z takes precedence.
    let body = &mut source["subcircuits"]["Box"];
    body["parts"]["Z"] = json!({"type":"constant","parameters":{"value":1},"state":"disabled"});
    body["layout"]["Z"] = json!({"x":-10,"y":0});
    body["nets"]["z"] = json!(["Z.out", "U.in"]);
    hints["PI"] = expected("X1/Z")["PI"].clone();
    assert_eq!(clocks(&source), hints);

    source["subcircuits"]["Box"]["nets"] = json!({"a":["U.out","Z.out","a.p"],"b":["V.out","b.p"]});
    assert_eq!(
        layout(&source, false)["error"]["reason"],
        "multipleSignalOutputs"
    );
}

#[test]
fn folding_a_signal_driver_saves_and_reports_inherited_clocks() {
    let folder = TestDirectory::new("fold-clock-driver");
    let fold = |file: &str, source: &Value, name: &str, ids: &[&str]| {
        std::fs::write(folder.0.join(file), source.to_string()).unwrap();
        let inspected = folder.run(&["inspect", file, "--json", "--only", "revision"], true);
        let ops = json!([{"op":"createSubcircuit","ids":ids,"name":name}]);
        std::fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
        let edited = folder.run(
            &[
                "apply",
                file,
                "--expect",
                inspected["revision"].as_str().unwrap(),
                "--ops",
                "ops.json",
                "--only",
                "receipt,layout",
            ],
            true,
        );
        assert_eq!(edited["receipt"]["created"], json!(["X1"]));
        let drawing = folder.run(&["layout", file, "--json"], true);
        assert_eq!(
            edited["layout"]["inheritedClocks"],
            drawing["inheritedClocks"]
        );
        drawing
    };

    let minimal = json!({
        "version":19,
        "parts":{
            "Ref":{"type":"constant","parameters":{"value":2}},
            "PI":{"type":"pi","parameters":{"kp":1,"ki":1,"min":-10,"max":10,"initialIntegral":0}}
        },
        "nets":{"ref":["Ref.out","PI.in"]},
        "layout":{},
        "simulation":{"timeStep_s":0.001,"stopTime_s":0.002}
    });
    let mut open = minimal.clone();
    open["nets"] = json!({});
    std::fs::write(folder.0.join("open.litzsim"), open.to_string()).unwrap();
    let hint = folder.run(
        &[
            "layout",
            "open.litzsim",
            "--json",
            "--only",
            "inheritedClocks",
        ],
        true,
    );
    let run = folder.run(&["run", "open.litzsim", "open.litzwave"], false);
    assert_eq!(hint["inheritedClocks"]["PI"]["state"], "unresolved");
    assert_eq!(run["error"]["relatedIds"], json!(["PI.in"]));
    assert_eq!(
        hint["inheritedClocks"]["PI"]["pin"],
        run["error"]["relatedIds"][0]
    );

    // A port on the outer block, not its inner consumer, needs wiring.
    let mut nested = minimal.clone();
    nested["parts"]["K"] = json!({"type":"gain","parameters":{"gain":1}});
    nested["nets"] = json!({"r":["Ref.out","K.in"],"k":["K.out","PI.in"]});
    fold("nested.litzsim", &nested, "Gain", &["K"]);
    let file = folder.0.join("nested.litzsim");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    saved["nets"].as_object_mut().unwrap().remove("r");
    std::fs::write(file, saved.to_string()).unwrap();
    let hint = folder.run(
        &[
            "layout",
            "nested.litzsim",
            "--json",
            "--only",
            "inheritedClocks",
        ],
        true,
    );
    let run = folder.run(&["run", "nested.litzsim", "nested.litzwave"], false);
    assert_eq!(run["error"]["relatedIds"], json!(["X1.r"]));
    assert_eq!(
        hint["inheritedClocks"]["PI"]["pin"],
        run["error"]["relatedIds"][0]
    );

    let drawing = fold("minimal.litzsim", &minimal, "Source", &["Ref"]);
    assert_eq!(drawing["inheritedClocks"]["PI"]["state"], "continuous");
    folder.run(&["run", "minimal.litzsim", "minimal.litzwave"], true);

    let mut buck: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    buck.as_object_mut().unwrap().remove("routes");
    let gates = buck["nets"]
        .as_object_mut()
        .unwrap()
        .remove("gate")
        .unwrap();
    buck["nets"]["PWM"] = gates;
    let drawing = fold(
        "buck.litzsim",
        &buck,
        "Pwm",
        &["PWM", "ZOH_V", "ZOH_I", "REF", "PI_I", "LOAD"],
    );
    assert_eq!(
        drawing["inheritedClocks"]["PI_V"]["clock"],
        json!({
            "mode":"pwm", "pwm":"X1/PWM_inner", "position":0.0
        })
    );
    assert_eq!(drawing["inheritedClocks"].as_object().unwrap().len(), 1);
    folder.run(&["run", "buck.litzsim", "buck.litzwave"], true);
}

#[test]
fn a_definition_with_blocks_flattens_inside_its_scope() {
    let folder = TestDirectory::new("subcircuit-flat");
    let nested = include_str!("../../litzsim-core/tests/subcircuits/nested.litzsim");
    std::fs::write(folder.0.join("nested.litzsim"), nested).unwrap();
    let args = [
        "inspect",
        "nested.litzsim",
        "--json",
        "--in",
        "Drive",
        "--only",
        "flat",
    ];
    let flat = folder.run(&args, true);
    assert_eq!(flat["flat"]["parts"]["S2/G1"]["parameters"]["gain"], 3.0);
    let figure = folder.run(
        &["schematic", "nested.litzsim", "drive.svg", "--in", "Drive"],
        true,
    );
    assert_eq!(figure["revision"], flat["revision"]);
    let svg = std::fs::read_to_string(folder.0.join("drive.svg")).unwrap();
    assert!(svg.contains(">S2</text>") && !svg.contains(">G1</text>"));
    // The resident process answers the same query and keeps serving.
    let mut child = folder
        .command()
        .arg("serve")
        .current_dir(&folder.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    for request in [
        json!({"op": "ping"}),
        json!({"op": "inspect", "file": "nested.litzsim", "in": "Drive", "only": "flat"}),
        json!({"op": "subcircuitBundle", "file": "nested.litzsim", "name": "Drive"}),
        json!({"op": "ping"}),
    ] {
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["ok"], true, "{request}: {response}");
        if request["op"] == "inspect" {
            assert_eq!(response["flat"], flat["flat"]);
        }
        if request["op"] == "subcircuitBundle" {
            let bundle = response["bundle"].as_object().unwrap();
            assert_eq!(bundle.keys().collect::<Vec<_>>(), ["Drive", "Stage"]);
        }
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn expanding_after_replacement_checks_the_external_sampler_clock() {
    check_replaced_clock(false);
}

#[test]
fn expanding_after_replacement_checks_the_blocks_own_clock_input() {
    check_replaced_clock(true);
}

fn check_replaced_clock(own_input: bool) {
    let dir = TestDirectory::new("replaced-clock");
    let pwm = json!({"type":"pwm","parameters":{"frequency_Hz":1e4,"duty":0.4}});
    let soc = |pwm: &str| json!({"mode":"onCenter","pwm":pwm});
    let mut document = json!({
        "version":36, "simulation":{"timeStep_s":1e-6,"stopTime_s":1e-3},
        "parts":{"X1":{"type":"subcircuit","definition":"Clock","parameters":{}},"PB":pwm},
        "subcircuits":{"Clock":{"parts":{"PWM1":pwm},"nets":{},"layout":{}}},
        "nets":{}, "layout":{}
    });
    let (target, sampler) = if own_input {
        document["parts"]["X1"]["clockInputs"] = json!({"sync":"X1/PWM1"});
        document["subcircuits"]["Clock"]["parts"]["S"] =
            json!({"type":"sampler","parameters":{"soc":soc("@sync")}});
        ("X1", "X1_S")
    } else {
        document["parts"]["S"] = json!({"type":"sampler","parameters":{"soc":soc("X1/PWM1")}});
        ("S", "S")
    };
    let fix = |pwm: &str| {
        if own_input {
            json!({"op":"setClockInput","id":"X1","input":"sync","pwm":pwm})
        } else {
            json!({"op":"setParameter","id":"S","key":"soc","value":soc(pwm)})
        }
    };
    let mut bundle = document["subcircuits"].clone();
    let parts = bundle["Clock"]["parts"].as_object_mut().unwrap();
    let carrier = parts.remove("PWM1").unwrap();
    parts.insert("Carrier".into(), carrier);
    let replace = json!({"op":"importSubcircuit","replace":true,"bundle":bundle,
                         "source":{"file":"source.litzsim","definition":"Clock"}});
    let expand = json!({"op":"expandSubcircuit","id":"X1"});
    let ops = json!([replace, expand]);
    let file = "clock.litzsim";
    let before = serde_json::to_vec(&document).unwrap();
    std::fs::write(dir.0.join(file), &before).unwrap();
    let initial = dir.run(&["inspect", file, "--json", "--only", "document"], true);
    let revision = initial["revision"].as_str().unwrap();
    let (mut child, mut input, mut output) = dir.serve();
    let mut apply = |ops: Value| {
        let request =
            json!({"op":"apply","document":document,"expectedRevision":revision,"ops":ops});
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0, "serve closed");
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let failed = apply(ops.clone());
    assert_eq!(failed["ok"], false);
    let error = &failed["error"];
    assert_eq!(error["code"], "operationFailed");
    assert_eq!(error["operation"], 2);
    assert_eq!(error["reason"], "clockTargetMissing");
    assert_eq!(error["targetId"], target);
    assert_eq!(error["relatedIds"], json!(["X1/PWM1"]));

    // The same connection and revision still accept either repair order.
    for (batch, expected) in [
        (json!([fix("PB"), replace, expand]), "PB"),
        (json!([replace, fix("X1/Carrier"), expand]), "X1_Carrier"),
    ] {
        let edited = apply(batch);
        assert_eq!(edited["ok"], true, "{edited}");
        assert_eq!(
            edited["document"]["parts"][sampler]["parameters"]["soc"]["pwm"],
            expected
        );
    }
    drop(input);
    assert!(child.wait().unwrap().success());

    std::fs::write(dir.0.join("ops.json"), ops.to_string()).unwrap();
    let rejected = dir.run(
        &["apply", file, "--expect", revision, "--ops", "ops.json"],
        false,
    );
    assert_eq!(rejected["error"], *error);
    assert_eq!(std::fs::read(dir.0.join(file)).unwrap(), before);
}

#[test]
fn subcircuit_lifecycle_batches_check_uses_and_restore_file_bytes() {
    let folder = TestDirectory::new("subcircuit-lifecycle");
    let file = "nested.litzsim";
    let mut source: Value = serde_json::from_slice(include_bytes!(
        "../../litzsim-core/tests/subcircuits/nested.litzsim"
    ))
    .unwrap();
    source["simulation"]["outputStart_s"] = json!(0.0002);
    let original = serde_json::to_vec_pretty(&source).unwrap();
    for path in [file, "snapshot.litzsim"] {
        std::fs::write(folder.0.join(path), &original).unwrap();
    }
    let inspected = folder.run(
        &["inspect", file, "--json", "--only", "document,revision"],
        true,
    );
    let before = inspected["revision"].as_str().unwrap();
    let apply = |batch: Value, scope: Option<&str>, ok| {
        std::fs::write(folder.0.join("ops.json"), batch.to_string()).unwrap();
        let mut args = vec!["apply", file, "--expect", before, "--ops", "ops.json"];
        if let Some(scope) = scope {
            args.extend(["--in", scope]);
        }
        folder.run(&args, ok)
    };
    let blocked = apply(
        json!([{"op":"removeSubcircuit","name":"Stage"}]),
        None,
        false,
    );
    assert_eq!(blocked["error"]["reason"], "inUse");
    assert_eq!(
        blocked["error"]["uses"],
        json!(["/subcircuits/Drive/parts/S1", "/subcircuits/Drive/parts/S2"])
    );
    let scoped_expand = apply(
        json!([{"op":"expandSubcircuit","id":"S1"}]),
        Some("Drive"),
        false,
    );
    assert!(
        scoped_expand["error"]["message"]
            .as_str()
            .unwrap()
            .contains("without --in")
    );
    assert_eq!(std::fs::read(folder.0.join(file)).unwrap(), original);

    for (batch, scope) in [
        (
            json!([{"op":"detachSubcircuit","id":"S1","name":"LocalStage"}]),
            Some("Drive"),
        ),
        (json!([{"op":"expandSubcircuit","id":"X1"}]), None),
        (
            json!([{"op":"expandSubcircuit","id":"X1"}, {"op":"removeSubcircuit","name":"Drive"}]),
            None,
        ),
    ] {
        let applied = apply(batch.clone(), scope, true);
        let after = folder.run(&["inspect", file, "--json", "--only", "revision"], true);
        assert_eq!(applied["simulationRevision"], after["simulationRevision"]);
        assert_eq!(
            applied["layout"]["simulationRevision"],
            after["simulationRevision"]
        );
        if let Some(name) = scope {
            let scoped = folder.run(
                &[
                    "inspect", file, "--json", "--in", name, "--only", "revision",
                ],
                true,
            );
            assert_eq!(scoped, after);
        }
        let saved: Value =
            serde_json::from_slice(&std::fs::read(folder.0.join(file)).unwrap()).unwrap();
        assert_eq!(saved["version"], 37);
        assert_eq!(saved["simulation"], inspected["document"]["simulation"]);
        match scope {
            Some(_) => {
                assert_eq!(
                    applied["document"]["subcircuits"]["Drive"]["parts"]["S1"]["definition"],
                    "LocalStage"
                );
                assert_eq!(
                    applied["document"]["subcircuits"]["Drive"]["parts"]["S2"]["definition"],
                    "Stage"
                );
            }
            None => {
                assert_eq!(applied["receipt"]["deleted"], json!(["X1"]));
                assert_eq!(
                    applied["document"]["subcircuits"].get("Drive").is_some(),
                    batch.as_array().unwrap().len() == 1
                );
            }
        }
        folder.run(
            &[
                "undo",
                file,
                "--expect",
                applied["receipt"]["afterRevision"].as_str().unwrap(),
                "--before",
                before,
                "--previous",
                "snapshot.litzsim",
            ],
            true,
        );
        assert_eq!(std::fs::read(folder.0.join(file)).unwrap(), original);
    }
}

#[test]
fn a_subcircuit_run_snapshot_alone_reproduces_the_waveform() {
    let folder = TestDirectory::new("subcircuit-run");
    let nested: Value = serde_json::from_str(include_str!(
        "../../litzsim-core/tests/subcircuits/nested.litzsim"
    ))
    .unwrap();
    let write =
        |file: &str, doc: &Value| std::fs::write(folder.0.join(file), doc.to_string()).unwrap();
    let mut source = json!({
        "version":17,"parts":{},"nets":{},"layout":{},
        "subcircuits":nested["subcircuits"],"simulation":nested["simulation"]
    });
    let mut target = nested.clone();
    target.as_object_mut().unwrap().remove("subcircuits");
    target["parts"].as_object_mut().unwrap().remove("X1");
    target["layout"].as_object_mut().unwrap().remove("X1");
    for pins in target["nets"].as_object_mut().unwrap().values_mut() {
        pins.as_array_mut()
            .unwrap()
            .retain(|pin| !pin.as_str().unwrap().starts_with("X1."));
    }
    let file = "nested.litzsim";
    let input = "source.litzsim";
    let relocated = "relocated.litzsim";
    write(file, &target);
    write(input, &source);
    let revision = || {
        folder.run(&["inspect", file, "--json", "--only", "revision"], true)["revision"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let import = |from: Option<&str>, replace: bool, ok: bool| {
        let rev = revision();
        let mut args = vec!["import", file, "--expect", &rev, "--name", "Drive"];
        if let Some(from) = from {
            args.extend(["--from", from]);
        }
        if replace {
            args.push("--replace");
        }
        folder.run(&args, ok)
    };
    let imported = import(Some(input), false, true);
    let path = folder.0.join(file);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(
        litzsim_core::circuit::Document::from_bytes(&bytes)
            .unwrap()
            .to_bytes(),
        bytes
    );
    assert_eq!(
        import(Some(input), false, true)["diskRevision"],
        imported["diskRevision"]
    );
    let ops = json!([
        {"op":"add","type":"subcircuit","definition":"Drive","grid":[8,0]},
        {"op":"setParameter","id":"X1","key":"kb","value":"k_total*2"},
        {"op":"connect","a":"STEP1.out","b":"X1.in"},
        {"op":"connect","a":"R1.p","b":"X1.p"},
        {"op":"connect","a":"R1.n","b":"X1.n"}
    ]);
    write("ops.json", &ops);
    folder.run(
        &["apply", file, "--expect", &revision(), "--ops", "ops.json"],
        true,
    );

    let copy = "블록 사본.litzsim";
    let export = ["export", file, copy, "--name", "Drive", "--block", "X1"];
    let before = revision();
    folder.run(&export, true);
    assert_eq!(revision(), before);
    assert_eq!(folder.run(&export, false)["error"]["code"], "fileExists");
    let saved = &folder.run(&["inspect", copy, "--json"], true)["document"];
    assert_eq!(saved["parts"]["X1"]["parameters"]["kb"], "k_total*2");
    let normalized = folder.run(&["inspect", input, "--json"], true);
    assert_eq!(saved["subcircuits"], normalized["document"]["subcircuits"]);

    source["subcircuits"]["Stage"]["parts"]["G1"]["parameters"]["gain"] = json!("2*k");
    write(input, &source);
    let collision = import(Some(input), false, false);
    assert_eq!(collision["error"]["targetId"], "Stage");
    let refreshed = import(None, true, true);
    assert_eq!(
        refreshed["document"]["parts"]["X1"]["parameters"]["kb"],
        "k_total*2"
    );
    assert_eq!(
        refreshed["document"]["subcircuits"]["Stage"]["parts"]["G1"]["parameters"]["gain"],
        "2*k"
    );

    std::fs::rename(folder.0.join(input), folder.0.join(relocated)).unwrap();
    assert!(
        import(None, true, false)["error"]["message"]
            .as_str()
            .unwrap()
            .contains("--from")
    );
    let relinked = import(Some(relocated), true, true);
    for name in ["Drive", "Stage"] {
        assert_eq!(
            relinked["document"]["subcircuits"][name]["source"]["file"],
            relocated
        );
    }
    let bytes = std::fs::read(&path).unwrap();
    let drive = &mut source["subcircuits"]["Drive"];
    drive["parts"].as_object_mut().unwrap().remove("p");
    drive["layout"].as_object_mut().unwrap().remove("p");
    drive["nets"]["out"] = json!(["Rs.n"]);
    write(relocated, &source);
    assert_eq!(import(None, true, false)["error"]["reason"], "inUse");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);

    let active = folder.run(&["run", file, "active.litzwave"], true);
    assert!(
        active["channels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "X1/S2/G1_out")
    );

    write(
        "ops.json",
        &json!([{"op":"setState","id":"G1","state":"bypassed"}]),
    );
    let changed = folder.run(
        &[
            "apply",
            file,
            "--expect",
            &revision(),
            "--ops",
            "ops.json",
            "--in",
            "Stage",
        ],
        true,
    );
    assert_eq!(
        changed["document"]["subcircuits"]["Stage"]["parts"]["G1"]["state"],
        "bypassed"
    );
    let bytes = std::fs::read(&path).unwrap();
    let checked = folder.run(&["inspect", file, "--json", "--in", "Stage"], true);
    assert_eq!(checked["document"]["parts"]["G1"]["state"], "bypassed");
    assert_eq!(
        litzsim_core::circuit::Document::from_bytes(&bytes)
            .unwrap()
            .to_bytes(),
        bytes
    );

    let started = folder.run(&["start", "nested.litzsim"], true);
    let run = PathBuf::from(started["runDirectory"].as_str().unwrap());
    terminal(&folder, run.to_str().unwrap(), "completed");
    // The snapshot keeps the definitions; it runs without the source file.
    std::fs::remove_file(folder.0.join("nested.litzsim")).unwrap();
    std::fs::remove_file(folder.0.join(relocated)).unwrap();
    let snapshot = run.join("circuit.litzsim");
    folder.run(&["run", snapshot.to_str().unwrap(), "again.litzwave"], true);
    let wave = run.join("result.litzwave");
    assert_eq!(
        std::fs::read(&wave).unwrap(),
        std::fs::read(folder.0.join("again.litzwave")).unwrap()
    );
    let staged = litzsim_core::waves::read(&wave).unwrap();
    assert!(staged.channels().iter().any(|c| c.name == "X1/Rs_A"));
    assert!(
        staged
            .channels()
            .iter()
            .all(|c| !c.name.ends_with("/G1_out"))
    );
    assert!(staged.rows().len() > 1);
}

#[test]
fn run_rejections_keep_the_english_diagnostic_and_identify_the_cause() {
    let folder = TestDirectory::new("run-reasons");
    let reject = |doc: &Value| {
        std::fs::write(folder.0.join("bad.litzsim"), doc.to_string()).unwrap();
        folder.run(&["run", "bad.litzsim", "bad.litzwave"], false)["error"].clone()
    };
    let check =
        |doc: &Value, code: &str, target: &str, message: &str, reason: &str, fields: Value| {
            let error = reject(doc);
            assert_eq!(error["code"], code, "{error}");
            assert_eq!(error["targetId"], target);
            assert_eq!(error["message"], message);
            assert_eq!(error["reason"], reason);
            for (key, value) in fields.as_object().unwrap() {
                assert_eq!(&error[key], value, "{key}: {error}");
            }
        };
    let buck: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    let mut base = buck.clone();
    base.as_object_mut().unwrap().remove("routes");
    let mut x = base.clone();
    x["nets"].as_object_mut().unwrap().remove("duty");
    x["parts"]["R"] = json!({"type":"constant","parameters":{"value":2}});
    x["nets"]["r"] = json!(["R.out", "PI.out"]);
    check(
        &x,
        "invalidCircuit",
        "PI.out",
        "Signal net has multiple outputs: R.out, PI.out",
        "multipleSignalOutputs",
        json!({"relatedIds": ["R.out", "PI.out"]}),
    );
    let mut x = base.clone();
    x["nets"].as_object_mut().unwrap().remove("duty");
    x["nets"]["input"] = json!(["V1.p", "Q1.d", "PI.out"]);
    check(
        &x,
        "invalidCircuit",
        "PI.out",
        "Cannot connect signal and electrical terminals: V1.p, PI.out",
        "mixedTerminalDomains",
        json!({"relatedIds": ["V1.p", "PI.out"]}),
    );
    let mut x = base.clone();
    x["nets"].as_object_mut().unwrap().remove("voltage_sense_2");
    x["nets"]["input"] = json!(["V1.p", "Q1.d", "INJ.in"]);
    check(
        &x,
        "invalidInjection",
        "INJ",
        "INJ: AC injection requires a signal net, got V1.p, INJ.in",
        "injectionRequiresSignal",
        json!({"relatedIds": ["V1.p", "INJ.in"]}),
    );
    let mut x = base.clone();
    x["parts"]["ZOH_V"]["parameters"]["soc"] = json!({"mode":"pwm","pwm":"PWM","position":2});
    check(
        &x,
        "invalidCircuit",
        "ZOH_V",
        "Clock position must be in [0, 1]",
        "clockPositionOutOfRange",
        json!({"actual": 2.0, "expected": {"minimum": 0, "maximum": 1}, "path": "/parts/ZOH_V/parameters/soc/position"}),
    );
    let mut x = base.clone();
    x["parts"]["R1"] = json!({"type":"variableResistor","parameters":{}});
    x["parts"]["REF"]["parameters"]["value"] = json!(0);
    x["nets"]["reference"] = json!(["REF.out", "ERR.in1", "R1.r"]);
    check(
        &x,
        "invalidCircuit",
        "R1",
        "R1.r requires a positive, finite resistance, got 0 Ω at 0 s",
        "invalidResistance",
        json!({"actual": 0.0, "expected": {"exclusiveMinimum": 0}, "relatedIds": ["R1.r"]}),
    );

    let mut x = base.clone();
    x["nets"].as_object_mut().unwrap().remove("gate_2");
    x["nets"]["reference"] = json!(["REF.out", "ERR.in1", "Q1.g"]);
    check(
        &x,
        "invalidCircuit",
        "Q1",
        "Q1.g requires a PWM or comparator output, got REF.out",
        "invalidGateDriver",
        json!({"relatedIds": ["Q1.g", "REF.out"]}),
    );
    x["parts"]["A"] = json!({"type":"not","parameters":{}});
    x["nets"]["driver"] = json!(["A.out", "Q1.g"]);
    x["nets"]["reference"] = json!(["REF.out", "ERR.in1", "A.in"]);
    check(
        &x,
        "invalidCircuit",
        "A",
        "A drives Q1.g but inverts REF.out: a NOT driving a gate requires a PWM, comparator or digital PWM gate output",
        "invalidGateInverterInput",
        json!({"relatedIds": ["Q1.g", "REF.out"], "chain": ["A"]}),
    );
    let mut two_not = x.clone();
    two_not["parts"]["B"] = json!({"type":"not","parameters":{}});
    two_not["nets"]["between"] = json!(["A.out", "B.in"]);
    two_not["nets"]["driver"] = json!(["B.out", "Q1.g"]);
    check(
        &two_not,
        "invalidCircuit",
        "A",
        "A drives Q1.g but inverts REF.out: a NOT driving a gate requires a PWM, comparator or digital PWM gate output",
        "invalidGateInverterInput",
        json!({"relatedIds": ["Q1.g", "REF.out"], "chain": ["A", "B"]}),
    );
    x["parts"]["A"] = json!({"type":"and","parameters":{"inputCount":2}});
    x["nets"]["duty"] = json!(["PI.out", "PWM.duty", "A.in1"]);
    x["nets"]["reference"] = json!(["REF.out", "ERR.in1", "A.in2"]);
    check(
        &x,
        "invalidCircuit",
        "A",
        "A drives Q1.g but reads PI.out: logic driving a gate reads only PWM or comparator outputs, digital or phase-shift PWM gates, and constants",
        "invalidGateLogicInput",
        json!({"relatedIds": ["Q1.g", "PI.out"], "chain": ["A"]}),
    );
    x["parts"]["B"] = x["parts"]["A"].clone();
    x["nets"]["ab"] = json!(["A.out", "B.in1"]);
    x["nets"]["driver"] = json!(["B.out", "Q1.g"]);
    x["nets"]["reference"] = json!(["REF.out", "ERR.in1", "A.in2", "B.in2"]);
    check(
        &x,
        "invalidCircuit",
        "A",
        "A drives Q1.g through B but reads PI.out: logic driving a gate reads only PWM or comparator outputs, digital or phase-shift PWM gates, and constants",
        "invalidGateLogicInput",
        json!({"relatedIds": ["Q1.g", "PI.out"], "chain": ["A", "B"]}),
    );

    let mut x = json!({
        "version":36,"simulation":{"timeStep_s":0.001,"stopTime_s":0.02},
        "parts":{"GND":{"type":"ground","parameters":{}},"V1":{"type":"dc","parameters":{"voltage_V":5}}},
        "layout":{},"nets":{"n":["GND.ref","V1.n","V1.p"]}
    });
    check(
        &x,
        "singularCircuit",
        "V1",
        "Ideal voltage constraint loop at 0 s: V1",
        "idealVoltageLoop",
        json!({"relatedIds": ["V1"]}),
    );
    x["parts"]["V2"] = x["parts"]["V1"].clone();
    x["nets"] = json!({"p":["V1.p","V2.p"],"n":["GND.ref","V1.n","V2.n"]});
    check(
        &x,
        "singularCircuit",
        "V2",
        "Ideal voltage constraint loop at 0 s: V2, V1",
        "idealVoltageLoop",
        json!({"relatedIds": ["V2", "V1"]}),
    );
    for key in ["timeStep_s", "stopTime_s"] {
        let mut invalid = x.clone();
        invalid["simulation"][key] = json!(0);
        check(
            &invalid,
            "invalidCircuit",
            key,
            "expected positive finite simulation time",
            "invalidSimulationTime",
            json!({"actual":0.0,"expected":{"exclusiveMinimum":0}}),
        );
    }
    x["simulation"]["outputStep_s"] = json!(0.0015);
    check(
        &x,
        "invalidCircuit",
        "outputStep_s",
        "must be a positive integer multiple of timeStep_s",
        "invalidOutputStep",
        json!({"actual": 0.0015, "expected": {"multipleOf": 0.001, "minMultiple": 1, "maxMultiple": 1_000_000_000_000u64}}),
    );
    x["simulation"]["outputStep_s"] = json!(0.001);
    x["simulation"]["outputStart_s"] = json!(0.02);
    check(
        &x,
        "invalidCircuit",
        "outputStart_s",
        "recording start time must be at least 0 and less than stopTime_s",
        "invalidOutputStart",
        json!({"actual": 0.02, "expected": {"minimum": 0, "exclusiveMaximum": 0.02}}),
    );

    let digital: Value =
        serde_json::from_str(include_str!("../../../examples/digital-pwm-buck.litzsim")).unwrap();
    for (mut doc, id, key, value) in [
        (buck.clone(), "R1", "resistance_ohm", 0),
        (buck, "PI", "min", 2),
        (digital, "DPWM1", "initialDuty", 2),
    ] {
        doc["parts"][id]["parameters"][key] = json!(value);
        let error = reject(&doc);
        assert_eq!(error["reason"], "domain", "{error}");
        assert_eq!(error["targetId"], id);
    }
}

#[test]
fn state_run_refusals_report_reasons_and_related_ids() {
    let folder = TestDirectory::new("state-run-refusal");
    let file = "state.litzsim";
    let reject = |document: &Value, reason: &str, target: &str, related: Value, message: &str| {
        std::fs::write(folder.0.join(file), document.to_string()).unwrap();
        for args in [vec!["run", file, "invalid.litzwave"], vec!["start", file]] {
            let response = folder.run(&args, false);
            assert_eq!(
                response["error"],
                json!({
                    "code":"invalidCircuit", "reason":reason, "targetId":target,
                    "relatedIds":related, "message":message
                })
            );
        }
        assert!(!folder.0.join("invalid.litzwave").exists());
    };
    let mut signal = json!({
        "version":18, "simulation":{"timeStep_s":1e-5,"stopTime_s":1e-4},
        "parts":{"A":{"type":"gain","parameters":{"gain":1}},
                 "B":{"type":"gain","parameters":{"gain":1}}},
        "nets":{"out":["A.out","B.in"]}, "layout":{}
    });
    for (state, reason, description) in [
        ("disabled", "disabledSignalDriver", "Disabled"),
        ("bypassed", "bypassedSignalDriver", "Bypassed"),
    ] {
        signal["parts"]["A"]["state"] = json!(state);
        reject(
            &signal,
            reason,
            "A",
            json!(["B.in"]),
            &format!("{description} part A leaves B.in without a signal driver"),
        );
    }

    let mut digital: Value =
        serde_json::from_slice(include_bytes!("../../../examples/digital-pwm-buck.litzsim"))
            .unwrap();
    digital["parts"]["DPWM1"]["state"] = json!("disabled");
    reject(
        &digital,
        "disabledSampleClock",
        "DPWM1",
        json!(["PI_V"]),
        "Disabled part DPWM1 provides the sample clock for PI_V",
    );

    let mut short: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    short["parts"]["Rshort"] =
        json!({"type":"resistor", "state":"bypassed", "parameters":{"resistance_ohm":1}});
    short["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .push(json!("Rshort.p"));
    short["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("Rshort.n"));
    reject(
        &short,
        "bypassShortCircuit",
        "Rshort",
        json!(["C1"]),
        "Bypassed parts Rshort short capacitor C1",
    );
}

#[test]
fn disabling_both_grounds_reports_every_ground_and_preserves_the_groundless_error() {
    let folder = TestDirectory::new("multiple-disabled-grounds");
    let file = "grounds.litzsim";
    let mut circuit: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    circuit["parts"]["G2"] = json!({"type":"ground","parameters":{}});
    circuit["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .push(json!("G2.ref"));
    let save =
        |document: &Value| std::fs::write(folder.0.join(file), document.to_string()).unwrap();
    save(&circuit);
    folder.run(&["run", file, "both-active.litzwave"], true);
    circuit["parts"]["G2"]["state"] = json!("disabled");
    save(&circuit);
    folder.run(&["run", file, "one-active.litzwave"], true);
    circuit["parts"]["GND"]["state"] = json!("disabled");
    save(&circuit);
    for args in [
        vec!["run", file, "both-disabled.litzwave"],
        vec!["start", file],
    ] {
        assert_eq!(
            folder.run(&args, false)["error"],
            json!({
                "code":"invalidCircuit", "reason":"disabledReferenceGround", "targetId":"G2",
                "relatedIds":["G2","GND"], "message":"Missing reference ground"
            })
        );
    }

    let parts = circuit["parts"].as_object_mut().unwrap();
    parts.remove("G2");
    parts.remove("GND");
    circuit["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "G2.ref" && pin != "GND.ref");
    circuit["layout"].as_object_mut().unwrap().remove("GND");
    save(&circuit);
    assert_eq!(
        folder.run(&["run", file, "no-grounds.litzwave"], false)["error"],
        json!({
            "code":"invalidCircuit", "reason":"missingReferenceGround", "targetId":"ground",
            "message":"Missing reference ground"
        })
    );
}

#[test]
fn ground_referenced_probe_requires_the_islands_reference() {
    let folder = TestDirectory::new("floating-probe");
    let file = "island.litzsim";
    let mut circuit = json!({
        "version":19,
        "simulation":{"timeStep_s":1e-5,"stopTime_s":1e-4},
        "parts":{
            "V":{"type":"dc","parameters":{"voltage_V":5}},
            "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "Rg":{"type":"resistor","parameters":{"resistance_ohm":10}},
            "P":{"type":"voltageProbe","parameters":{}},
            "M":{"type":"voltmeter","parameters":{}},
            "G":{"type":"ground","parameters":{}}
        },
        "nets":{"a":["V.p","P.p","M.p","R.p"],
                "b":["V.n","M.n","R.n","Rg.p"],"g":["G.ref","Rg.n"]},
        "layout":{}
    });
    let save = |doc: &Value| std::fs::write(folder.0.join(file), doc.to_string()).unwrap();
    save(&circuit);
    folder.run(&["run", file, "grounded.litzwave"], true);

    circuit["parts"]["G"]["state"] = json!("disabled");
    save(&circuit);
    let ground = folder.run(&["run", file, "disabled-ground.litzwave"], false);
    assert_eq!(ground["error"]["targetId"], "G");
    assert_eq!(ground["error"]["reason"], "disabledReferenceGround");
    assert_eq!(
        ground["error"]["message"],
        "Missing reference ground: G is disabled"
    );
    assert!(ground["error"].get("relatedIds").is_none());
    circuit["parts"]["G"]
        .as_object_mut()
        .unwrap()
        .remove("state");

    circuit["parts"]["Rg"]["state"] = json!("disabled");
    circuit["parts"]["G2"] = json!({"type":"ground","parameters":{}});
    circuit["parts"]["G3"] = json!({"type":"ground","parameters":{}});
    circuit["nets"]["g3"] = json!(["G3.ref"]);
    circuit["nets"]["b"]
        .as_array_mut()
        .unwrap()
        .push(json!("G2.ref"));
    save(&circuit);
    folder.run(&["run", file, "second-ground.litzwave"], true);
    circuit["parts"]["G2"]["state"] = json!("disabled");
    let reject = |circuit: &Value| {
        save(circuit);
        let run = folder.run(&["run", file, "invalid.litzwave"], false);
        assert_eq!(run["error"]["targetId"], "P");
        assert_eq!(run["error"]["reason"], "floatingReference");
        assert_eq!(run["error"]["relatedIds"], json!(["a", "b"]));
        assert!(
            run["error"]["message"]
                .as_str()
                .unwrap()
                .contains("nets: a, b")
        );
        assert!(!folder.0.join("invalid.litzwave").exists());
    };
    reject(&circuit);
    let started = folder.run(&["start", file], true);
    let run = started["runDirectory"].as_str().unwrap();
    let failed = terminal(&folder, run, "failed");
    assert_eq!(failed["error"]["reason"], "floatingReference");
    assert_eq!(failed["error"]["targetId"], "P");
    assert_eq!(failed["error"]["relatedIds"], json!(["a", "b"]));
    assert!(!Path::new(run).join("result.litzwave").exists());

    circuit["parts"].as_object_mut().unwrap().remove("Rg");
    circuit["parts"].as_object_mut().unwrap().remove("G2");
    circuit["nets"]["b"].as_array_mut().unwrap().pop();
    circuit["nets"]["b"].as_array_mut().unwrap().pop();
    circuit["nets"]["g"].as_array_mut().unwrap().pop();
    let first = circuit["nets"]["a"].take();
    circuit["nets"]["a"] = circuit["nets"]["b"].take();
    circuit["nets"]["b"] = first;
    reject(&circuit);

    circuit["parts"].as_object_mut().unwrap().remove("P");
    circuit["nets"]["b"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "P.p");
    save(&circuit);
    folder.run(&["run", file, "differential.litzwave"], true);
    let stats = folder.run(
        &[
            "measure",
            "differential.litzwave",
            "--channel",
            "M_V",
            "--from",
            "0",
            "--to",
            "1e-4",
        ],
        true,
    );
    let average = stats["channels"][0]["average"].as_f64().unwrap();
    assert!((average - 5.0).abs() < 1e-12);
}

#[test]
fn legacy_examples_keep_their_waveforms_and_save_as_the_latest_version() {
    let folder = TestDirectory::new("migration");
    // v26 wrote "inf" for a missing limit. The other limit stops at zero.
    let no_limit = include_str!("../../../tests/fixtures/v26/integrator-no-limit.litzsim");
    let no_limit_now = no_limit.replacen("\"version\": 26", "\"version\": 37", 1);
    for (version, old, current) in [
        (
            17,
            include_bytes!("../../../tests/fixtures/v17/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            17,
            include_bytes!("../../../tests/fixtures/v17/cllc-stage.litzsim").as_slice(),
            include_bytes!("../../../examples/cllc-stage.litzsim").as_slice(),
        ),
        (
            18,
            include_bytes!("../../../tests/fixtures/v18/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            19,
            include_bytes!("../../../tests/fixtures/v19/buck.litzsim").as_slice(),
            include_bytes!("../../../tests/fixtures/solver/buck.litzsim").as_slice(),
        ),
        (
            20,
            include_bytes!("../../../tests/fixtures/v20/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            21,
            include_bytes!("../../../tests/fixtures/v21/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            23,
            include_bytes!("../../../tests/fixtures/v23/integrator-oscillator.litzsim").as_slice(),
            include_bytes!("../../../examples/integrator-oscillator.litzsim").as_slice(),
        ),
        (
            22,
            include_bytes!("../../../tests/fixtures/v22/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            24,
            include_bytes!("../../../tests/fixtures/v24/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            25,
            include_bytes!("../../../tests/fixtures/v25/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            26,
            include_bytes!("../../../tests/fixtures/v26/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (26, no_limit.as_bytes(), no_limit_now.as_bytes()),
        (
            27,
            include_bytes!("../../../tests/fixtures/v27/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            27,
            include_bytes!("../../../tests/fixtures/v27/divide.litzsim").as_slice(),
            include_bytes!("../../../examples/divide.litzsim").as_slice(),
        ),
        (
            28,
            include_bytes!("../../../tests/fixtures/v28/synchronous-buck.litzsim").as_slice(),
            include_bytes!("../../../examples/synchronous-buck.litzsim").as_slice(),
        ),
        // A phase-shift PWM without legs keeps its two legs.
        (
            29,
            include_bytes!("../../../tests/fixtures/v29/clllc-current-loop.litzsim").as_slice(),
            include_bytes!("../../../examples/clllc-current-loop.litzsim").as_slice(),
        ),
        (
            29,
            include_bytes!("../../../tests/fixtures/v29/synchronous-buck.litzsim").as_slice(),
            include_bytes!("../../../examples/synchronous-buck.litzsim").as_slice(),
        ),
        // The numbers of a fixed sampling clock stay numbers.
        (
            31,
            include_bytes!("../../../tests/fixtures/v31/buck-voltage-loop.litzsim").as_slice(),
            include_bytes!("../../../examples/buck-voltage-loop.litzsim").as_slice(),
        ),
        (
            33,
            include_bytes!("../../../tests/fixtures/v33/pfc.litzsim").as_slice(),
            include_bytes!("../../../examples/pfc.litzsim").as_slice(),
        ),
        (
            34,
            include_bytes!("../../../tests/fixtures/v34/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            36,
            include_bytes!("../../../tests/fixtures/v36/buck-transfer-function.litzsim").as_slice(),
            include_bytes!("../../../examples/buck-transfer-function.litzsim").as_slice(),
        ),
        // The chosen integration method is dropped, whichever it was.
        (
            35,
            include_bytes!("../../../tests/fixtures/v35/rc.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            35,
            include_bytes!("../../../tests/fixtures/v35/rc-backward-euler.litzsim").as_slice(),
            include_bytes!("../../../examples/rc.litzsim").as_slice(),
        ),
        (
            35,
            include_bytes!("../../../tests/fixtures/v35/cllc-stage.litzsim").as_slice(),
            include_bytes!("../../../examples/cllc-stage.litzsim").as_slice(),
        ),
        // An NMOS without a body diode forward voltage keeps its diode at zero volts.
        (
            32,
            include_bytes!("../../../tests/fixtures/v32/synchronous-buck.litzsim").as_slice(),
            include_bytes!("../../../examples/synchronous-buck.litzsim").as_slice(),
        ),
    ] {
        let original = folder.0.join("old.litzsim");
        let current_file = folder.0.join("current.litzsim");
        std::fs::write(&original, old).unwrap();
        std::fs::write(&current_file, current).unwrap();
        let opened = folder.run(&["inspect", "old.litzsim", "--json"], true);
        // Upgrading a file preserves bends and never opts into fixed routes.
        // Compare revisions against today's circuit with the legacy drawing.
        let mut reference: Value = serde_json::from_slice(current).unwrap();
        let legacy: Value = serde_json::from_slice(old).unwrap();
        let restore_drawing = |sheet: &mut Value, prior: &Value| {
            for key in ["layout", "bends", "routes"] {
                sheet.as_object_mut().unwrap().remove(key);
                if let Some(drawing) = prior.get(key) {
                    sheet[key] = drawing.clone();
                }
            }
        };
        restore_drawing(&mut reference, &legacy);
        // The v29 charger predates the three specification variables. Keep
        // its existing tank and frequency variables in the revision check.
        if version == 29 && reference["parts"].get("Bat").is_some() {
            let resolved = folder.run(
                &[
                    "inspect",
                    "current.litzsim",
                    "--json",
                    "--only",
                    "resolvedParameters",
                ],
                true,
            );
            for name in ["Vin", "Vbat", "Pout"] {
                reference["variables"]
                    .as_object_mut()
                    .unwrap()
                    .remove(name)
                    .unwrap();
            }
            for (id, key) in [
                ("Bus", "voltage_V"),
                ("Bat", "voltage_V"),
                ("CAl", "initialVoltage_V"),
                ("CBh", "initialVoltage_V"),
                ("REF", "value"),
            ] {
                reference["parts"][id]["parameters"][key] =
                    resolved["resolvedParameters"][id][key].clone();
            }
        }
        if let Some(defs) = reference
            .get_mut("subcircuits")
            .and_then(Value::as_object_mut)
        {
            for (name, body) in defs {
                restore_drawing(body, &legacy["subcircuits"][name]);
                // The v17 CLLC used literal component values. Migration does not
                // introduce the shared variables in today's example.
                if legacy["subcircuits"][name].get("variables").is_none()
                    && let Some(vars) = body.as_object_mut().unwrap().remove("variables")
                {
                    let resolved = folder.run(
                        &[
                            "inspect",
                            "current.litzsim",
                            "--json",
                            "--in",
                            name,
                            "--only",
                            "resolvedParameters",
                        ],
                        true,
                    );
                    for (id, part) in body["parts"].as_object_mut().unwrap() {
                        for (key, value) in part["parameters"].as_object_mut().unwrap() {
                            if value.as_str().is_some_and(|v| vars.get(v).is_some()) {
                                *value = resolved["resolvedParameters"][id][key].clone();
                            }
                        }
                    }
                }
            }
        }
        std::fs::write(folder.0.join("reference.litzsim"), reference.to_string()).unwrap();
        let expected = folder.run(&["inspect", "reference.litzsim", "--json"], true);
        assert_eq!(opened["upgradedFromVersion"], version);
        assert_eq!(opened["document"]["version"], 37);
        assert_eq!(opened["revision"], expected["revision"]);
        folder.run(&["run", "old.litzsim", "old.litzwave"], true);
        folder.run(&["run", "current.litzsim", "current.litzwave"], true);
        let read_wave = |name| std::fs::read(folder.0.join(name)).unwrap();
        assert_eq!(read_wave("old.litzwave"), read_wave("current.litzwave"));
        for name in ["old.litzwave", "current.litzwave"] {
            std::fs::remove_file(folder.0.join(name)).unwrap();
        }
        assert_eq!(std::fs::read(&original).unwrap(), old);

        // A no-op still saves the upgraded file over its old on-disk baseline.
        std::fs::write(folder.0.join("empty.json"), "[]").unwrap();
        folder.run(
            &[
                "apply",
                "old.litzsim",
                "--expect",
                opened["revision"].as_str().unwrap(),
                "--ops",
                "empty.json",
                "--only",
                "receipt",
            ],
            true,
        );
        let saved = folder.run(&["inspect", "old.litzsim", "--json"], true);
        assert_eq!(saved["document"]["version"], 37);
        assert!(saved.get("upgradedFromVersion").is_none());
        assert_eq!(saved["revision"], expected["revision"]);
        assert_ne!(saved["diskRevision"], opened["diskRevision"]);
    }
}

#[test]
fn replacing_unedited_examples_preserves_raw_bytes() {
    use litzsim_core::circuit::{SaveMode, open, save};
    use std::fs;

    if !save_test::run_in_isolated_process() {
        return;
    }
    let folder = TestDirectory::new("unchanged-save");
    let path = folder.0.join("circuit.litzsim");
    let replace = |bytes: &[u8]| {
        fs::write(&path, bytes).unwrap();
        let opened = open(&path).unwrap();
        let revision = save(
            &path,
            &opened.document,
            SaveMode::Replace {
                expected_disk_revision: &opened.disk_revision,
            },
        )
        .unwrap();
        (opened, revision)
    };
    let check_unchanged = |file: &str, bytes: &[u8]| {
        let (opened, revision) = replace(bytes);
        assert_eq!(revision, opened.disk_revision, "{file}");
        assert_eq!(fs::read(&path).unwrap(), bytes, "{file}");
    };
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for file in [
        "rc.litzsim",
        "rlc.litzsim",
        "buck-probe.litzsim",
        "control-signals.litzsim",
        "rc-load-step.litzsim",
        // Saved routes, including those inside subcircuit definitions.
        "boost-dcm.litzsim",
        "boost-parallel-inductors.litzsim",
        "bridge-boost.litzsim",
        "buck.litzsim",
        "buck-analog-open-loop.litzsim",
        "buck-analog-pi.litzsim",
        "buck-dual-loop.litzsim",
        "buck-series-inductors.litzsim",
        "buck-transfer-function.litzsim",
        "buck-s-variables.litzsim",
        "clamp-buck.litzsim",
        "cllc-stage.litzsim",
        "clllc-current-loop.litzsim",
        "digital-pwm-buck.litzsim",
        "half-wave.litzsim",
        "ideal-transformer.litzsim",
        "interleaved-buck.litzsim",
        "pfc-cllc-system.litzsim",
        "pfc-stage.litzsim",
        "pfc.litzsim",
        "synchronous-buck.litzsim",
        "three-phase-dq.litzsim",
    ] {
        let source = fs::read_to_string(examples.join(file)).unwrap();
        check_unchanged(file, source.as_bytes());
        // Exercise both line endings regardless of the checkout's Git settings.
        let alternate = if source.contains("\r\n") {
            source.replace("\r\n", "\n")
        } else {
            source.replace('\n', "\r\n")
        };
        check_unchanged(file, alternate.as_bytes());
    }

    let check_normalized = |source: &Value| {
        let (opened, revision) = replace(&serde_json::to_vec(source).unwrap());
        assert_ne!(revision, opened.disk_revision);
        assert_eq!(fs::read(&path).unwrap(), opened.document.to_bytes());
    };
    for nested in [false, true] {
        let mut source = port_route_case(nested);
        check_unchanged("compact routes", &serde_json::to_vec(&source).unwrap());
        let sheet = if nested {
            &mut source["subcircuits"]["Parent"]
        } else {
            &mut source
        };
        // A redundant collinear point must still trigger a canonical save.
        sheet["routes"]["a"]["points"] = json!([[-6, 2], [6, 2], [0, 2]]);
        sheet["routes"]["a"]["edges"] = json!([[0, 2], [2, 1]]);
        check_normalized(&source);
    }
    let mut empty = port_route_case(false);
    empty["subcircuits"]["A"]["routes"] = json!({});
    check_normalized(&empty);

    let mut explicit: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    explicit["parts"]["C1"]["parameters"]["esr_ohm"] = json!(1e-6);
    explicit["parts"]["V1"]["parameters"]["internalResistance_ohm"] = json!(0);
    check_normalized(&explicit);
}

#[test]
fn same_path_cli_saves_omit_explicit_show_name_default() {
    let folder = TestDirectory::new("show-name-default");
    let mut explicit: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    explicit["parts"]["R1"]["showName"] = json!(true);
    let source = serde_json::to_vec(&explicit).unwrap();
    let apply_file = "apply.litzsim";
    let serve_path = folder.0.join("serve.litzsim");
    std::fs::write(folder.0.join(apply_file), &source).unwrap();
    std::fs::write(&serve_path, &source).unwrap();
    std::fs::write(
        folder.0.join("ops.json"),
        r#"[{"op":"setShowName","id":"R1","show":true}]"#,
    )
    .unwrap();
    let inspected = folder.run(&["inspect", apply_file, "--json"], true);
    let revision = inspected["revision"].as_str().unwrap();
    folder.run(
        &[
            "apply", apply_file, "--expect", revision, "--ops", "ops.json",
        ],
        true,
    );

    let (mut child, mut input, mut output) = folder.serve();
    let mut request = |request: Value| -> Value {
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["ok"], true, "{response}");
        response
    };
    let opened = request(json!({"op": "inspect", "file": serve_path}));
    request(json!({
        "op": "save", "file": serve_path, "document": opened["document"],
        "expectedDiskRevision": opened["diskRevision"],
    }));
    drop(input);
    assert!(child.wait().unwrap().success());

    let contains_show_name = |path| {
        let saved: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        saved["parts"]["R1"].get("showName").is_some()
    };
    assert_eq!(
        [
            ("apply", contains_show_name(folder.0.join(apply_file))),
            ("serve save", contains_show_name(serve_path)),
        ],
        [("apply", false), ("serve save", false)]
    );
}

#[test]
fn timed_switch_edit_saves_and_undo_restores_the_original_circuit() {
    use std::fs;

    let folder = TestDirectory::new("timed-switch");
    let file = "circuit.litzsim";
    let path = folder.0.join(file);
    let before = include_bytes!("../../../examples/rc-load-step.litzsim");
    fs::write(&path, before).unwrap();
    fs::write(folder.0.join("before.litzsim"), before).unwrap();
    let original = folder.run(&["inspect", file, "--json"], true);
    let revision = original["revision"].as_str().unwrap();
    fs::write(
        folder.0.join("ops.json"),
        json!([
            {"op": "setParameter", "id": "SW1", "key": "initiallyClosed", "value": 1},
            {"op": "setParameter", "id": "SW1", "key": "switchTime_s", "value": 0.0009}
        ])
        .to_string(),
    )
    .unwrap();
    let edited = folder.run(
        &["apply", file, "--expect", revision, "--ops", "ops.json"],
        true,
    );
    let edited_revision = edited["receipt"]["afterRevision"].as_str().unwrap();
    let reopened = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(reopened["revision"], edited_revision);
    assert_eq!(reopened["document"], edited["document"]);
    assert_eq!(
        reopened["document"]["parts"]["SW1"]["parameters"],
        json!({"initiallyClosed": 1.0, "switchTime_s": 0.0009})
    );
    let layout = folder.run(&["layout", file, "--json"], true);
    assert_eq!(layout["pins"]["SW1.p"]["netId"], "branch");
    assert_eq!(layout["pins"]["SW1.n"]["netId"], "ground");
    assert_eq!(layout["issues"], json!([]));
    folder.run(&["run", file, "edited.litzwave"], true);
    folder.run(
        &[
            "undo",
            file,
            "--expect",
            edited_revision,
            "--before",
            revision,
            "--previous",
            "before.litzsim",
        ],
        true,
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn undo_and_redo_restore_snapshots_of_an_older_version() {
    use std::fs;

    let folder = TestDirectory::new("old-snapshot");
    let file = "circuit.litzsim";
    let path = folder.0.join(file);
    let before = include_str!("../../../tests/fixtures/v27/divide.litzsim");
    let after = before.replacen("{\"value\": 1}", "{\"value\": 2}", 1);
    assert_ne!(before, after);
    fs::write(&path, before).unwrap();
    fs::write(folder.0.join("before.litzsim"), before).unwrap();
    fs::write(folder.0.join("after.litzsim"), after).unwrap();
    let inspect = || folder.run(&["inspect", file, "--json"], true);
    let original = inspect();
    assert_eq!(original["upgradedFromVersion"], 27);
    let revision = original["revision"].as_str().unwrap();
    fs::write(
        folder.0.join("ops.json"),
        r#"[{"op":"setParameter","id":"NUM","key":"value","value":2}]"#,
    )
    .unwrap();
    let edited = folder.run(
        &["apply", file, "--expect", revision, "--ops", "ops.json"],
        true,
    );
    let edited_revision = edited["receipt"]["afterRevision"].as_str().unwrap();
    let saved = fs::read(&path).unwrap();
    let undo = |snapshot, ok| {
        let args = [
            "undo",
            file,
            "--expect",
            edited_revision,
            "--before",
            revision,
            "--previous",
            snapshot,
        ];
        folder.run(&args, ok)
    };

    // A snapshot that cannot be read leaves the circuit alone.
    fs::write(
        folder.0.join("broken.litzsim"),
        before.replacen("DIV1.den", "DIV1.b", 1),
    )
    .unwrap();
    assert_eq!(
        undo("broken.litzsim", false)["error"]["code"],
        "invalidCircuit"
    );
    assert_eq!(fs::read(&path).unwrap(), saved);

    undo("before.litzsim", true);
    let undone = inspect();
    assert_eq!(undone["upgradedFromVersion"], Value::Null);
    assert_eq!(undone["revision"], revision);
    assert_eq!(undone["document"], original["document"]);

    let args = [
        "redo",
        file,
        "--expect",
        revision,
        "--after",
        edited_revision,
        "--next",
        "after.litzsim",
    ];
    folder.run(&args, true);
    assert_eq!(inspect()["document"], edited["document"]);
    assert_eq!(fs::read(&path).unwrap(), saved);

    // A snapshot of the current version keeps its own formatting.
    let compact = serde_json::to_vec(&original["document"]).unwrap();
    fs::write(folder.0.join("compact.litzsim"), &compact).unwrap();
    undo("compact.litzsim", true);
    assert_eq!(fs::read(&path).unwrap(), compact);
}

#[test]
fn sum_port_edits_save_and_restore_current_format() {
    use std::fs;

    let folder = TestDirectory::new("sum");
    let file = "circuit.litzsim";
    let path = folder.0.join(file);
    let current = include_str!("../../../examples/control-signals.litzsim");
    let old_parameters = current.replace(
        r#""inputs": "|+-", "iconShape": "round""#,
        r#""sign1": 1, "sign2": -1"#,
    );
    assert_ne!(old_parameters, current);
    fs::write(&path, old_parameters).unwrap();
    let rejected = folder.run(&["inspect", file, "--json"], false);
    assert_eq!(rejected["error"]["code"], "invalidCircuit");
    assert_eq!(rejected["error"]["targetId"], "SUM1");

    fs::write(&path, current).unwrap();
    fs::write(folder.0.join("before.litzsim"), current).unwrap();
    let opened = folder.run(&["inspect", file, "--json"], true);
    let revision = opened["revision"].as_str().unwrap();
    assert_eq!(
        opened["document"]["parts"]["SUM1"]["parameters"],
        json!({"inputs": "|+-", "iconShape": "round"})
    );
    let apply = |expected: &str, ops: Value, ok: bool| {
        fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
        folder.run(
            &["apply", file, "--expect", expected, "--ops", "ops.json"],
            ok,
        )
    };
    let noop = apply(revision, json!([]), true);
    assert_eq!(noop["diskRevision"], opened["diskRevision"]);
    assert_eq!(fs::read(&path).unwrap(), current.as_bytes());

    let edited = apply(
        revision,
        json!([
            {"op": "setParameter", "id": "SUM1", "key": "inputs", "value": "|+--"},
            {"op": "connect", "a": "STEP1.out", "b": "SUM1.in3"}
        ]),
        true,
    );
    let edited_revision = edited["receipt"]["afterRevision"].as_str().unwrap();
    let edited_bytes = fs::read(&path).unwrap();
    fs::write(folder.0.join("expanded.litzsim"), &edited_bytes).unwrap();
    let reopened = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(reopened["document"], edited["document"]);
    assert_eq!(reopened["revision"], edited_revision);
    assert_eq!(
        reopened["document"]["parts"]["SUM1"]["parameters"],
        json!({"inputs": "|+--", "iconShape": "round"})
    );

    let shrink = json!({"op": "setParameter", "id": "SUM1", "key": "inputs", "value": "|+-"});
    let refused = apply(
        edited_revision,
        json!([
            {"op": "move", "id": "SUM1", "grid": [100, 100]},
            shrink
        ]),
        false,
    );
    assert_eq!(refused["error"]["targetId"], "SUM1");
    assert_eq!(refused["error"]["operation"], 2);
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("SUM1.in3")
    );
    assert_eq!(fs::read(&path).unwrap(), edited_bytes);

    let shrunk = apply(
        edited_revision,
        json!([
            {"op": "disconnect", "pin": "SUM1.in3"},
            shrink
        ]),
        true,
    );
    assert_eq!(shrunk["receipt"]["afterRevision"], revision);
    folder.run(
        &[
            "undo",
            file,
            "--expect",
            revision,
            "--before",
            edited_revision,
            "--previous",
            "expanded.litzsim",
        ],
        true,
    );
    assert_eq!(fs::read(&path).unwrap(), edited_bytes);
    folder.run(
        &[
            "undo",
            file,
            "--expect",
            edited_revision,
            "--before",
            revision,
            "--previous",
            "before.litzsim",
        ],
        true,
    );
    assert_eq!(fs::read(&path).unwrap(), current.as_bytes());
}

#[test]
fn control_connections_are_checked_on_load_and_edit_and_undo_restores_bytes() {
    use std::fs;

    let folder = TestDirectory::new("control-signals");
    let file = "circuit.litzsim";
    let path = folder.0.join(file);
    let before = include_bytes!("../../../examples/control-signals.litzsim");
    fs::write(&path, before).unwrap();
    let original = folder.run(&["inspect", file, "--json"], true);
    let revision = original["revision"].as_str().unwrap();
    let ops_file = folder.0.join("ops.json");
    fs::write(
        &ops_file,
        json!([
            {"op": "add", "type": "gain", "grid": [21, 5]},
            {"op": "connect", "a": "GAIN1.out", "b": "GAIN2.in"},
            {"op": "setParameter", "id": "RAMP1", "key": "sampleClock", "value": {"mode": "fixed", "frequency_Hz": 8, "phase_deg": 0}},
            {"op": "setRecording", "id": "GAIN2", "quantity": "output", "enabled": true}
        ])
        .to_string(),
    )
    .unwrap();
    let edited = folder.run(
        &["apply", file, "--expect", revision, "--ops", "ops.json"],
        true,
    );
    let edited_revision = edited["receipt"]["afterRevision"].as_str().unwrap();
    let reopened = folder.run(&["inspect", file, "--json"], true);
    assert_eq!(reopened["revision"], edited_revision);
    assert_eq!(reopened["diskRevision"], edited["diskRevision"]);
    assert_eq!(reopened["document"], edited["document"]);
    assert_eq!(
        reopened["document"]["parts"]["RAMP1"]["parameters"]["sampleClock"]["frequency_Hz"],
        8
    );
    assert_eq!(
        reopened["document"]["nets"]["scaled"],
        json!(["GAIN1.out", "LIM1.in", "GAIN2.in"])
    );
    let drawn = folder.run(&["layout", file, "--json"], true);
    assert_eq!(drawn["pins"]["GAIN1.out"]["signalDirection"], "output");
    assert_eq!(drawn["pins"]["GAIN2.in"]["signalDirection"], "input");
    assert!(drawn["symbols"].as_array().unwrap().iter().all(|part| {
        part["recordable"] == json!(["output"]) && !part["strokes"].as_array().unwrap().is_empty()
    }));
    let wave = folder.run(&["run", file, "result.litzwave"], true);
    assert!(
        wave["channels"]
            .as_array()
            .unwrap()
            .contains(&json!({"name": "GAIN2_out", "unit": "1", "partPath": "GAIN2"}))
    );

    let edited_bytes = fs::read(&path).unwrap();
    for (ops, terminals, problem) in [
        (
            json!([{"op": "add", "type": "resistor"},
                {"op": "connect", "a": "GAIN2.in", "b": "R1.p"}]),
            ["GAIN2.in", "R1.p"],
            "signal and electrical",
        ),
        (
            // Two inputs can belong to distinct driven nets. Merging from
            // input to input still encounters both outputs.
            json!([{"op": "connect", "a": "LIM1.in", "b": "SUM1.in1"}]),
            ["GAIN1.out", "CONST1.out"],
            "multiple outputs",
        ),
    ] {
        fs::write(&ops_file, ops.to_string()).unwrap();
        let response = folder.run(
            &[
                "apply",
                file,
                "--expect",
                edited_revision,
                "--ops",
                "ops.json",
            ],
            false,
        );
        let error = &response["error"];
        assert_eq!(error["operation"], ops.as_array().unwrap().len());
        let message = error["message"].as_str().unwrap();
        assert!(message.contains(problem) && terminals.iter().all(|pin| message.contains(pin)));
        assert_eq!(fs::read(&path).unwrap(), edited_bytes);
    }

    for (terminal, problem) in [
        ("LIM1.out", "multiple outputs"),
        ("V1.p", "signal and electrical"),
    ] {
        let mut malformed = reopened["document"].clone();
        malformed["parts"]["V1"] = json!({
            "type": "dc", "parameters": {"voltage_V": 5}
        });
        malformed["nets"]["scaled"]
            .as_array_mut()
            .unwrap()
            .push(json!(terminal));
        fs::write(folder.0.join("invalid.litzsim"), malformed.to_string()).unwrap();
        let response = folder.run(&["inspect", "invalid.litzsim", "--json"], false);
        assert_eq!(response["error"]["targetId"], terminal);
        let message = response["error"]["message"].as_str().unwrap();
        assert!(
            message.contains(problem)
                && message.contains("GAIN1.out")
                && message.contains(terminal)
        );
    }

    fs::write(folder.0.join("previous.litzsim"), before).unwrap();
    let restored = folder.run(
        &[
            "undo",
            file,
            "--expect",
            edited_revision,
            "--before",
            revision,
            "--previous",
            "previous.litzsim",
        ],
        true,
    );
    assert_eq!(restored["receipt"]["afterRevision"], revision);
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn serves_json_lines_until_stdin_closes() {
    let directory = TestDirectory::new("serve");
    let (mut child, mut input, mut output) = directory.serve();
    let pong = json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") });
    for (request, expected) in [
        (r#"{"op":"ping"}"#, pong.clone()),
        (
            "{",
            json!({ "ok": false, "error": { "code": "invalidJson", "message": "Invalid JSON" } }),
        ),
        (
            r#"{"op":"unknown"}"#,
            json!({ "ok": false, "error": { "code": "unknownOperation", "message": "Unknown operation" } }),
        ),
        (r#"{"op":"ping"}"#, pong),
    ] {
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), expected);
    }
    let mut request = |request: Value, expected_ok: bool| -> Value {
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["ok"], expected_ok, "{}: {response}", request["op"]);
        response
    };
    // A draft with an unresolved interval must not take down the shared server.
    let mut rc: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    rc["simulation"]["timeStep_s"] = json!("10u");
    let inspected = request(json!({"op":"inspect","document":rc}), true);
    let copy = request(json!({"op":"copy","document":rc,"partIds":["R1"]}), true);
    let pasted = request(
        json!({"op":"paste","document":rc,"expectedRevision":inspected["revision"],"text":copy["text"],"grid":[10,10]}),
        true,
    );
    assert_eq!(pasted["document"]["simulation"]["timeStep_s"], "10u");
    request(json!({"op":"ping"}), true);
    let bundled_catalog = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let buck = bundled_catalog.join("synchronous-buck.litzsim");
    let mut broken: Value = serde_json::from_slice(&std::fs::read(&buck).unwrap()).unwrap();
    broken["parts"]["CAR1"]["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("phase_deg")
        .unwrap();
    let missing = directory.temporary_root().join("missing-phase.litzsim");
    std::fs::write(&missing, broken.to_string()).unwrap();
    let inspect = json!({"op":"inspect", "file":buck});
    let before = request(inspect.clone(), true);
    let rejected = request(json!({"op":"inspect", "file":missing}), false);
    assert_eq!(rejected["error"]["code"], "invalidCircuit");
    assert_eq!(rejected["error"]["targetId"], "CAR1");
    assert_eq!(rejected["error"]["message"], "missing parameter: phase_deg");
    assert_eq!(request(inspect, true)["revision"], before["revision"]);

    let bundled = request(
        json!({ "op": "listExamples", "directory": bundled_catalog }),
        true,
    );
    let catalog: Value =
        serde_json::from_str(include_str!("../../../examples/catalog.json")).unwrap();
    assert_eq!(bundled["examples"], catalog);
    let legacy_catalog = json!([{
        "file": "legacy.litzsim", "title": "Legacy", "description": "An old example"
    }]);
    let legacy_directory = TestDirectory::new("legacy-example-catalog");
    std::fs::write(
        legacy_directory.0.join("catalog.json"),
        legacy_catalog.to_string(),
    )
    .unwrap();
    let legacy = request(
        json!({ "op": "listExamples", "directory": legacy_directory.0 }),
        true,
    );
    assert_eq!(legacy["examples"], legacy_catalog);
    let blank = request(json!({ "op": "new" }), true);
    let edited = request(
        json!({
            "op": "apply", "document": blank["document"], "expectedRevision": blank["revision"],
            "ops": [{"op": "add", "type": "ammeter", "grid": [8, 4]}]
        }),
        true,
    );
    assert_eq!(edited["receipt"]["created"], json!(["AM1"]));
    assert_eq!(
        edited["layout"]["revision"],
        edited["receipt"]["afterRevision"]
    );
    assert_eq!(edited["layout"]["pins"]["AM1.p"]["at"], json!([224, 128]));
    assert_eq!(
        edited["layout"]["symbols"][0]["currentArrow"]["to"],
        json!([266, 137])
    );
    let inspection = request(
        json!({ "op": "inspect", "document": edited["document"] }),
        true,
    );
    assert_eq!(inspection["pinPositions"]["AM1.p"], json!([7, 4]));
    assert_eq!(
        inspection["measurements"]["AM1"],
        json!({
            "quantity": "current", "unit": "A", "fromPin": "p", "toPin": "n", "partPath": "AM1"
        })
    );
    assert_eq!(inspection["missingPins"], json!(["AM1.n", "AM1.p"]));
    let compact = request(
        json!({
            "op": "apply", "document": blank["document"], "expectedRevision": blank["revision"],
            "ops": [{"op": "add", "type": "ammeter", "grid": [8, 4]}], "only": "receipt"
        }),
        true,
    );
    assert_eq!(
        compact,
        json!({"ok":true,"receipt":edited["receipt"],"revision":inspection["revision"],
            "simulationRevision":inspection["simulationRevision"]})
    );
    let mut undo = json!({
        "op": "undo", "document": edited["document"], "expectedAfter": inspection["revision"],
        "expectedBefore": edited["receipt"]["beforeRevision"],
        "previous": blank["document"]
    });
    let undone = request(undo.clone(), true);
    assert_eq!(undone["document"], blank["document"]);
    assert_eq!(undone["receipt"]["afterRevision"], blank["revision"]);
    assert_eq!(undone["layout"]["revision"], blank["revision"]);
    assert_eq!(undone["layout"]["symbols"], json!([]));
    undo["previous"] = edited["document"].clone();
    let rejected = request(undo, false);
    assert_eq!(rejected["error"]["code"], "previousMismatch");
    assert_eq!(rejected["error"]["targetId"], "previous");
    assert_eq!(rejected["error"]["actual"], inspection["revision"]);

    let file = directory.0.join("circuit.litzsim");
    let saved = request(
        json!({ "op": "save", "file": file, "document": edited["document"] }),
        true,
    );
    let opened = request(json!({ "op": "inspect", "file": file }), true);
    assert_eq!(opened["diskRevision"], saved["diskRevision"]);
    assert_eq!(opened["document"], edited["document"]);
    let check = json!({
        "op": "inspect", "file": file, "expectedDiskRevision": opened["diskRevision"]
    });
    assert_eq!(
        request(check.clone(), true),
        json!({ "ok": true, "unchanged": true })
    );
    let mut from_file = directory.run(&["layout", "circuit.litzsim", "--json"], true);
    from_file.as_object_mut().unwrap().remove("ok");
    assert_eq!(from_file, edited["layout"]);
    for (key, source) in [
        ("file", json!(file)),
        ("document", edited["document"].clone()),
    ] {
        let mut drawn = request(json!({ "op": "layout", key: source }), true);
        drawn.as_object_mut().unwrap().remove("ok");
        assert_eq!(drawn, edited["layout"]);
    }
    let replaced = request(
        json!({
            "op": "save", "file": file, "document": undone["document"],
            "expectedDiskRevision": opened["diskRevision"]
        }),
        true,
    );
    let reopened = request(json!({ "op": "inspect", "file": file }), true);
    assert_eq!(reopened["diskRevision"], replaced["diskRevision"]);
    assert_eq!(reopened["document"], blank["document"]);
    assert_eq!(request(check, true), reopened);

    #[cfg(windows)]
    {
        use litzsim_core::circuit::REPLACE_RETRY_DELAYS;
        use std::fs::{self, OpenOptions};
        use std::os::windows::fs::OpenOptionsExt;
        use std::time::{Duration, Instant};

        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_WRITE: u32 = 0x2;
        let original = fs::read(&file).unwrap();
        // This test process holds the file without delete sharing while the CLI saves.
        let _reader = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&file)
            .unwrap();
        let retry_budget: Duration = REPLACE_RETRY_DELAYS.into_iter().sum();
        let started = Instant::now();
        let rejected = request(
            json!({
                "op": "save", "file": file, "document": edited["document"],
                "expectedDiskRevision": reopened["diskRevision"]
            }),
            false,
        );
        let elapsed = started.elapsed();
        // Include CLI round-trip, disk I/O and Windows scheduler overhead.
        assert!(
            elapsed >= retry_budget,
            "replacement took {elapsed:?} with a {retry_budget:?} sleep budget"
        );
        assert_eq!(rejected["error"]["code"], "ioError");
        let path = file.canonicalize().unwrap();
        let message = rejected["error"]["message"].as_str().unwrap();
        assert!(
            message.starts_with(&format!("Could not replace {}: ", path.display())),
            "{message}"
        );
        assert_eq!(fs::read(&file).unwrap(), original);
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[cfg(windows)]
#[test]
fn replacing_a_readonly_circuit_reports_the_destination() {
    use litzsim_core::circuit::{Document, SaveMode, save};
    use std::fs;

    if !save_test::run_in_isolated_process() {
        return;
    }
    let directory = TestDirectory::new("readonly-save");
    let path = directory.0.join("circuit.litzsim");
    let original = include_bytes!("../../../examples/rc.litzsim");
    let disk_revision = save(
        &path,
        &Document::from_bytes(original).unwrap(),
        SaveMode::New,
    )
    .unwrap();
    let path = path.canonicalize().unwrap();
    let permissions = fs::metadata(&path).unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();

    let result = save(
        &path,
        &Document::new(),
        SaveMode::Replace {
            expected_disk_revision: &disk_revision,
        },
    );
    fs::set_permissions(&path, permissions).unwrap();

    let error = result.unwrap_err();
    assert_eq!(error.code, "ioError");
    assert!(
        error
            .message
            .starts_with(&format!("Could not replace {}: ", path.display())),
        "{}",
        error.message
    );
    assert_eq!(
        litzsim_core::circuit::open(&path).unwrap().disk_revision,
        disk_revision
    );
}

#[test]
fn wrap_with_equal_limits_names_the_failed_operation() {
    let folder = TestDirectory::new("wrap-limits");
    let source = json!({
        "version":36, "simulation":{"timeStep_s":1e-6,"stopTime_s":0.04},
        "layout":{}, "nets":{}, "parts":{"I":{"type":"integrator",
            "parameters":{"initialValue":0,"min":0,"max":0}}}
    });
    std::fs::write(folder.0.join("case.litzsim"), source.to_string()).unwrap();
    let revision = folder.run(
        &["inspect", "case.litzsim", "--json", "--only", "revision"],
        true,
    );
    let ops = json!([{"op":"setParameter","id":"I","key":"limitMode","value":"wrap"}]);
    std::fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
    let response = folder.run(
        &[
            "apply",
            "case.litzsim",
            "--expect",
            revision["revision"].as_str().unwrap(),
            "--ops",
            "ops.json",
        ],
        false,
    );
    let error = &response["error"];
    assert_eq!(error["reason"], "domain");
    assert_eq!(error["path"], "/parts/I/parameters/min");
    assert_eq!(error["operation"], 1);
}

#[test]
fn file_commands_round_trip_and_reject_failed_batches() {
    // Keep the noncanonical disk snapshot and its required bends.
    let source = include_str!("../../../tests/fixtures/v19/buck.litzsim").replacen(
        r#""version": 19"#,
        r#""version": 37"#,
        1,
    );
    let buck = source.as_bytes();
    const PFC: &[u8] = include_bytes!("../../../tests/fixtures/archived-pfc-v1.litzsim");
    let cleanup = TestDirectory::new("file");
    let directory = &cleanup.0;
    std::fs::write(directory.join("buck.litzsim"), buck).unwrap();
    std::fs::write(directory.join("snapshot.litzsim"), buck).unwrap();
    std::fs::write(directory.join("pfc.litzsim"), PFC).unwrap();
    let run = |args: &[&str], ok| cleanup.run(args, ok);
    let original = run(&["inspect", "buck.litzsim", "--json"], true);
    let original_layout = run(&["layout", "buck.litzsim", "--json"], true);
    let before = original["revision"].as_str().unwrap();
    assert_ne!(original["diskRevision"], original["revision"]);
    assert_eq!(original["pinNets"]["Q1.g"], "gate");
    assert_eq!(original["pinPositions"]["Q1.d"], json!([7, 2]));
    assert_eq!(original["pinPositions"]["Q1.g"], json!([8, 3]));
    assert_eq!(original["pinPositions"]["Q1.s"], json!([9, 2]));
    assert_eq!(original["measurements"]["VC"]["fromPin"], "p");

    let apply = |ok| {
        run(
            &[
                "apply",
                "buck.litzsim",
                "--expect",
                before,
                "--ops",
                "ops.json",
            ],
            ok,
        )
    };
    let ops = directory.join("ops.json");
    std::fs::write(
        &ops,
        r#"[
        {"op":"mirror","id":"Q1","axis":"horizontal"},
        {"op":"disconnect","pin":"Q1.missing"}
    ]"#,
    )
    .unwrap();
    let failure = apply(false);
    assert_eq!(failure["error"]["operation"], 2);
    assert_eq!(failure["error"]["targetId"], "Q1.missing");
    assert_eq!(std::fs::read(directory.join("buck.litzsim")).unwrap(), buck);
    std::fs::write(
        &ops,
        r#"[{"op":"setRecording","id":"PWM","quantity":"current","enabled":true}]"#,
    )
    .unwrap();
    let unsupported = apply(false);
    assert_eq!(unsupported["error"]["operation"], 1);
    assert_eq!(unsupported["error"]["targetId"], "PWM");
    assert_eq!(std::fs::read(directory.join("buck.litzsim")).unwrap(), buck);

    std::fs::write(
        &ops,
        r#"[
        {"op":"mirror","id":"Q1","axis":"horizontal"},
        {"op":"setParameter","id":"R1","key":"resistance_ohm","value":47},
        {"op":"rename","id":"VC","newId":"Vout"},
        {"op":"setSimulation","key":"outputStart_s","value":0.000001},
        {"op":"setRecording","id":"L1","quantity":"voltage","enabled":true},
        {"op":"setRecording","id":"L1","quantity":"current","enabled":true},
        {"op":"setShowName","id":"R1","show":false},
        {"op":"setShowValue","id":"L1","show":false}
    ]"#,
    )
    .unwrap();
    let edited = apply(true);
    assert_eq!(edited["receipt"]["beforeRevision"], before);
    assert_eq!(edited["receipt"]["renamed"], json!({"VC": "Vout"}));
    let after = edited["receipt"]["afterRevision"].as_str().unwrap();
    let stored = run(&["inspect", "buck.litzsim", "--json"], true);
    assert_eq!(stored["revision"], after);
    assert_eq!(stored["diskRevision"], edited["diskRevision"]);
    assert_eq!(stored["document"]["layout"]["Q1"]["mirror"], "horizontal");
    assert_eq!(stored["document"]["version"], 37);
    assert_eq!(stored["document"]["parts"]["R1"]["showName"], false);
    assert_eq!(stored["document"]["parts"]["L1"]["showValue"], false);
    assert!(stored["document"]["parts"]["R1"].get("showValue").is_none());
    assert_eq!(stored["document"]["simulation"]["outputStart_s"], 1e-6);
    assert_eq!(
        stored["document"]["parts"]["L1"]["record"],
        json!({"voltage": true, "current": true})
    );
    assert_eq!(stored["pinPositions"]["Q1.d"], json!([9, 2]));
    assert_eq!(stored["pinPositions"]["Q1.g"], json!([8, 3]));
    assert_eq!(stored["pinPositions"]["Q1.s"], json!([7, 2]));
    assert_eq!(stored["pinNets"]["Vout.p"], "output");
    assert_eq!(stored["measurements"]["Vout"]["fromPin"], "p");
    assert_eq!(
        stored["document"]["parts"]["R1"]["parameters"]["resistance_ohm"].as_f64(),
        Some(47.0)
    );

    let restored = run(
        &[
            "undo",
            "buck.litzsim",
            "--expect",
            after,
            "--before",
            before,
            "--previous",
            "snapshot.litzsim",
        ],
        true,
    );
    assert_eq!(restored["receipt"]["afterRevision"], before);
    let final_read = run(&["inspect", "buck.litzsim", "--json"], true);
    assert_eq!(final_read["document"], original["document"]);
    assert_eq!(final_read["pinPositions"], original["pinPositions"]);
    assert_eq!(final_read["diskRevision"], original["diskRevision"]);
    assert_eq!(restored["diskRevision"], final_read["diskRevision"]);
    assert_eq!(restored["document"], final_read["document"]);
    assert_eq!(std::fs::read(directory.join("buck.litzsim")).unwrap(), buck);
    assert_eq!(
        run(&["layout", "buck.litzsim", "--json"], true),
        original_layout
    );

    let rejected = run(
        &[
            "apply",
            "pfc.litzsim",
            "--expect",
            before,
            "--ops",
            "ops.json",
        ],
        false,
    );
    assert!(
        rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unsupported circuit version: 1")
    );
    assert_eq!(std::fs::read(directory.join("pfc.litzsim")).unwrap(), PFC);
}

#[test]
fn deleting_a_part_before_reusing_its_id_reports_the_deletion_and_undo_restores_file() {
    let folder = TestDirectory::new("rename-reused-id");
    let file = folder.0.join("buck.litzsim");
    let original = include_bytes!("../../../examples/buck.litzsim");
    std::fs::write(&file, original).unwrap();
    std::fs::write(folder.0.join("snapshot.litzsim"), original).unwrap();
    std::fs::write(
        folder.0.join("ops.json"),
        r#"[{"op":"delete","id":"R1"},{"op":"rename","id":"VC","newId":"R1"}]"#,
    )
    .unwrap();
    let inspect = folder.run(&["inspect", "buck.litzsim", "--json"], true);
    let before = inspect["revision"].as_str().unwrap();
    let edited = folder.run(
        &[
            "apply",
            "buck.litzsim",
            "--expect",
            before,
            "--ops",
            "ops.json",
        ],
        true,
    );
    let receipt = &edited["receipt"];
    assert_eq!(receipt["deleted"], json!(["R1"]));
    assert_eq!(receipt["renamed"], json!({"VC": "R1"}));
    assert_eq!(receipt["created"], json!([]));
    assert_eq!(receipt["modified"], json!([]));
    assert_eq!(edited["document"]["parts"]["R1"]["type"], "voltmeter");

    folder.run(
        &[
            "undo",
            "buck.litzsim",
            "--expect",
            receipt["afterRevision"].as_str().unwrap(),
            "--before",
            before,
            "--previous",
            "snapshot.litzsim",
        ],
        true,
    );
    assert_eq!(std::fs::read(&file).unwrap(), original);
}

fn renamed_buck_capacitor_runs() -> (
    (Value, litzsim_core::waves::Waveform),
    (Value, litzsim_core::waves::Waveform),
) {
    use litzsim_core::waves;

    let folder = TestDirectory::new("rename-capacitor");
    let mut input: Value = serde_json::from_slice(include_bytes!(
        "../../../tests/fixtures/solver/buck.litzsim"
    ))
    .unwrap();
    for part in ["D1", "Q1"] {
        input["parts"][part]["record"] = json!({"voltage":true,"current":true});
    }
    std::fs::write(
        folder.0.join("buck.litzsim"),
        serde_json::to_vec(&input).unwrap(),
    )
    .unwrap();
    let run = |output| folder.run(&["run", "buck.litzsim", output], true);
    let first = run("before.litzwave");
    let inspect = folder.run(&["inspect", "buck.litzsim", "--json"], true);
    std::fs::write(
        folder.0.join("ops.json"),
        r#"[{"op":"rename","id":"C1","newId":"Zlast"}]"#,
    )
    .unwrap();
    let edited = folder.run(
        &[
            "apply",
            "buck.litzsim",
            "--expect",
            inspect["revision"].as_str().unwrap(),
            "--ops",
            "ops.json",
        ],
        true,
    );
    assert_eq!(edited["receipt"]["renamed"], json!({"C1": "Zlast"}));
    let second = run("after.litzwave");
    let before = waves::read(&folder.0.join("before.litzwave")).unwrap();
    let after = waves::read(&folder.0.join("after.litzwave")).unwrap();
    ((first, before), (second, after))
}

#[test]
fn renaming_a_buck_capacitor_preserves_output_voltage_within_relative_tolerance() {
    use litzsim_core::waves;

    let ((_, before), (_, after)) = renamed_buck_capacitor_runs();
    assert_eq!(before.channels(), after.channels());
    let column = before
        .channels()
        .iter()
        .position(|channel| channel.name == "VC_V")
        .unwrap();
    // Compare the voltage limits on the integration grid and at natural
    // commutations. A limit can be recorded more than once at an edge.
    let split = |wave: &waves::Waveform| {
        let mut grid: Vec<(f64, f64, f64)> = Vec::new();
        let mut events: Vec<(f64, f64, f64)> = Vec::new();
        for row in wave.rows() {
            let time = row[0];
            let point = (time / 1e-7).round() * 1e-7;
            let scheduled = (point - time).abs() <= 8.0 * f64::EPSILON * time;
            let (samples, at, tolerance) = if scheduled {
                (&mut grid, point, 0.0)
            } else {
                (&mut events, time, 1e-12)
            };
            let voltage = row[column];
            match samples.last_mut() {
                Some((start, _, right)) if at - *start <= tolerance => *right = voltage,
                _ => samples.push((at, voltage, voltage)),
            }
        }
        (grid, events)
    };
    let (old_grid, old_events) = split(&before);
    let (new_grid, new_events) = split(&after);
    let same_voltage = |time: f64, old: f64, new: f64| {
        assert!(
            (old - new).abs() <= 1e-9 * old.abs().max(new.abs()),
            "VC_V at {time} s: {old} vs {new}"
        );
    };
    for (old, new) in [(old_grid, new_grid), (old_events, new_events)] {
        assert_eq!(old.len(), new.len(), "distinct comparison times");
        for ((old_time, old_left, old_right), (new_time, new_left, new_right)) in
            old.into_iter().zip(new)
        {
            assert!(
                (old_time - new_time).abs() <= 1e-12 * old_time,
                "{old_time:e} vs {new_time:e}"
            );
            same_voltage(old_time, old_left, new_left);
            same_voltage(old_time, old_right, new_right);
        }
    }
}

#[test]
fn renaming_a_recorded_inductor_preserves_samples_and_undo_restores_file() {
    use litzsim_core::waves;

    let folder = TestDirectory::new("rename-recording");
    let file = folder.0.join("buck.litzsim");
    let ops = folder.0.join("ops.json");
    std::fs::write(
        &file,
        include_bytes!("../../../tests/fixtures/solver/buck.litzsim"),
    )
    .unwrap();
    let inspect = folder.run(&["inspect", "buck.litzsim", "--json"], true);
    let apply = |revision, operation: &str| {
        std::fs::write(&ops, operation).unwrap();
        folder.run(
            &[
                "apply",
                "buck.litzsim",
                "--expect",
                revision,
                "--ops",
                "ops.json",
            ],
            true,
        )
    };
    let recorded = apply(
        inspect["revision"].as_str().unwrap(),
        r#"[{"op":"setRecording","id":"L1","quantity":"current","enabled":true}]"#,
    );
    let before = recorded["receipt"]["afterRevision"].as_str().unwrap();
    let original = std::fs::read(&file).unwrap();
    std::fs::write(folder.0.join("snapshot.litzsim"), &original).unwrap();
    folder.run(&["run", "buck.litzsim", "before.litzwave"], true);

    let renamed = apply(before, r#"[{"op":"rename","id":"L1","newId":"Lmain"}]"#);
    assert_eq!(renamed["receipt"]["renamed"], json!({"L1": "Lmain"}));
    folder.run(&["run", "buck.litzsim", "after.litzwave"], true);
    let previous = waves::read(&folder.0.join("before.litzwave")).unwrap();
    let current = waves::read(&folder.0.join("after.litzwave")).unwrap();
    let previous_column = previous
        .channels()
        .iter()
        .position(|channel| channel.name == "L1_A")
        .unwrap();
    let current_column = current
        .channels()
        .iter()
        .position(|channel| channel.name == "Lmain_A")
        .unwrap();
    assert!(
        current
            .channels()
            .iter()
            .all(|channel| channel.name != "L1_A")
    );
    assert_eq!(current.channels()[current_column].unit, "A");
    assert!(previous.rows().len() > 0);
    assert!(
        previous
            .rows()
            .map(|row| (row[0].to_bits(), row[previous_column].to_bits()))
            .eq(current
                .rows()
                .map(|row| (row[0].to_bits(), row[current_column].to_bits())))
    );

    folder.run(
        &[
            "undo",
            "buck.litzsim",
            "--expect",
            renamed["receipt"]["afterRevision"].as_str().unwrap(),
            "--before",
            before,
            "--previous",
            "snapshot.litzsim",
        ],
        true,
    );
    assert_eq!(std::fs::read(&file).unwrap(), original);
}

#[test]
fn undo_rejects_a_buck_snapshot_for_edited_rc() {
    const RC: &[u8] = include_bytes!("../../../examples/rc.litzsim");
    const BUCK: &[u8] = include_bytes!("../../../examples/buck.litzsim");
    let directory = TestDirectory::new("previous-mismatch");
    let rc = directory.0.join("u.litzsim");
    std::fs::write(&rc, RC).unwrap();
    std::fs::write(directory.0.join("buck.litzsim"), BUCK).unwrap();
    std::fs::write(
        directory.0.join("sp.json"),
        r#"[{"op":"setParameter","id":"R1","key":"resistance_ohm","value":2200}]"#,
    )
    .unwrap();

    let initial = directory.run(&["inspect", "u.litzsim", "--json"], true);
    let edited = directory.run(
        &[
            "apply",
            "u.litzsim",
            "--expect",
            initial["revision"].as_str().unwrap(),
            "--ops",
            "sp.json",
        ],
        true,
    );
    let current = directory.run(&["inspect", "u.litzsim", "--json"], true);
    let edited_bytes = std::fs::read(&rc).unwrap();
    let rejected = directory.run(
        &[
            "undo",
            "u.litzsim",
            "--expect",
            current["revision"].as_str().unwrap(),
            "--before",
            edited["receipt"]["beforeRevision"].as_str().unwrap(),
            "--previous",
            "buck.litzsim",
        ],
        false,
    );

    let buck = directory.run(&["inspect", "buck.litzsim", "--json"], true);
    assert_eq!(rejected["error"]["code"], "previousMismatch");
    assert_eq!(rejected["error"]["targetId"], "previous");
    assert_eq!(rejected["error"]["expected"], initial["revision"]);
    assert_eq!(rejected["error"]["actual"], buck["revision"]);
    assert_eq!(std::fs::read(&rc).unwrap(), edited_bytes);
}

fn terminal(directory: &TestDirectory, run: &str, state: &str) -> Value {
    let start = std::time::Instant::now();
    loop {
        let status = directory.run(&["status", run], true);
        if status["state"] == state {
            return status;
        }
        assert!(
            status["state"] == "running" || status["state"] == "stopping",
            "unexpected terminal status: {status}"
        );
        assert!(start.elapsed() < SOLVER_WAIT_TIMEOUT, "{status}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn write_long_rc(folder: &TestDirectory) {
    let mut document: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    document["simulation"]["stopTime_s"] = json!(100_000.0);
    document["simulation"]["outputStep_s"] = json!(1.0);
    std::fs::write(folder.0.join("long.litzsim"), document.to_string()).unwrap();
}

#[test]
fn simultaneous_starts_admit_one_run_per_circuit_file() {
    use std::fs;
    let folder = TestDirectory::new("simultaneous-starts");
    write_long_rc(&folder);
    fs::copy(
        folder.0.join("long.litzsim"),
        folder.0.join("other.litzsim"),
    )
    .unwrap();
    // Four starts of each of two circuit files in one folder race for admission.
    let children: Vec<_> = ["long.litzsim", "other.litzsim"]
        .iter()
        .flat_map(|file| std::iter::repeat_n(*file, 4))
        .map(|file| {
            let child = folder
                .command()
                .args(["start", file])
                .current_dir(&folder.0)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            (file, child)
        })
        .collect();
    let mut admitted = Vec::new();
    let mut rejected = Vec::new();
    for (file, child) in children {
        let output = child.wait_with_output().unwrap();
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        if output.status.success() {
            admitted.push((file, response));
        } else {
            rejected.push(response);
        }
    }

    // Admitting a third circuit prunes only its own runs while both keep running.
    let root = folder.0.join("runs/rc");
    for second in 0..10 {
        let id = format!("20000101-0000{second:02}");
        fs::create_dir_all(root.join(&id)).unwrap();
        let status = json!({ "runId": id, "circuit": "rc.litzsim", "startedAt": second,
            "revision": "old", "state": "completed", "simulatedTime": 1, "stopTime": 1,
            "solverPid": null });
        fs::write(root.join(&id).join("status.json"), status.to_string()).unwrap();
        fs::File::create_new(root.join(&id).join("status.lock")).unwrap();
    }
    fs::write(
        folder.0.join("rc.litzsim"),
        include_bytes!("../../../examples/rc.litzsim"),
    )
    .unwrap();
    let rc = folder.run(&["start", "rc.litzsim"], true);
    terminal(&folder, rc["runDirectory"].as_str().unwrap(), "completed");
    let running: Vec<_> = admitted
        .iter()
        .map(|(file, response)| {
            let path = response["runDirectory"].as_str().unwrap();
            let stem = Path::new(file).file_stem().unwrap();
            assert!(
                Path::new(path)
                    .parent()
                    .unwrap()
                    .ends_with(Path::new("runs").join(stem))
            );
            let deadline = std::time::Instant::now() + SOLVER_WAIT_TIMEOUT;
            let status = loop {
                let st = folder.run(&["status", path], true);
                if st["writtenTime"].as_f64().is_some() {
                    break st;
                }
                assert!(std::time::Instant::now() < deadline, "{st}");
                std::thread::sleep(std::time::Duration::from_millis(20));
            };
            let live = folder.run(
                &[
                    "wave",
                    path,
                    "--channel",
                    "VC_V",
                    "--from",
                    "0",
                    "--to",
                    &status["writtenTime"].to_string(),
                    "--pixels",
                    "20",
                ],
                true,
            );
            assert_eq!(live["complete"], false, "{live}");
            assert!(
                live["writtenTime"].as_f64().unwrap() >= status["writtenTime"].as_f64().unwrap(),
                "{live} vs {status}"
            );
            status["state"].clone()
        })
        .collect();

    for (_, response) in &admitted {
        let path = response["runDirectory"].as_str().unwrap();
        folder.run(&["stop", path], true);
        terminal(&folder, path, "canceled");
        assert!(!PathBuf::from(path).join("result.pending").exists());
    }
    let files: Vec<_> = admitted.iter().map(|(file, _)| *file).collect();
    assert_eq!(files, ["long.litzsim", "other.litzsim"], "{admitted:?}");
    assert_eq!(rejected.len(), 6, "{rejected:?}");
    assert!(
        rejected
            .iter()
            .all(|r| r["error"]["code"] == "runInProgress")
    );
    assert_eq!(rc["pruned"], json!(["20000101-000000"]));
    assert_eq!(running, [json!("running"), json!("running")]);
}

fn reserved_supervisor(
    folder: &TestDirectory,
    owned: bool,
) -> (PathBuf, std::fs::File, std::process::Child) {
    use std::fs::{self, File, OpenOptions};

    let root = folder.0.join("runs/rc");
    let run = root.join("1-2-0");
    fs::create_dir_all(&run).unwrap();
    fs::write(
        run.join("circuit.litzsim"),
        include_bytes!("../../../examples/rc.litzsim"),
    )
    .unwrap();
    let source = litzsim_core::circuit::open(&run.join("circuit.litzsim")).unwrap();
    File::create_new(run.join("status.lock")).unwrap();
    fs::write(
        run.join("status.json"),
        json!({
            "runId": "1-2-0", "circuit": "rc.litzsim", "startedAt": 0, "revision": source.revision,
            "simulationRevision": source.document.simulation_revision(),
            "state": "running", "simulatedTime": 0, "stopTime": source.document.stop_time_s(), "solverPid": null,
        })
        .to_string(),
    )
    .unwrap();

    // Keep the actual supervisor from starting the solver until the test is ready.
    let gate = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(root.join("admission.lock"))
        .unwrap();
    gate.lock().unwrap();
    let mut command = folder.command();
    command.arg("_supervise").arg(&run);
    if owned {
        command.arg("--owned").stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    let supervisor = command.spawn().unwrap();
    fs::write(
        root.join("rc.litzsim.starting"),
        json!({
            "run_id": "1-2-0", "supervisor_pid": supervisor.id(),
        })
        .to_string(),
    )
    .unwrap();
    (run, gate, supervisor)
}

#[test]
fn stop_before_supervisor_claims_reservation_cancels_without_spawning_solver() {
    let folder = TestDirectory::new("early-stop");
    let (run, gate, mut supervisor) = reserved_supervisor(&folder, false);
    let path = run.to_str().unwrap();
    let stopped = folder.run(&["stop", path], true);
    drop(gate);
    assert!(supervisor.wait().unwrap().success());
    assert_eq!(stopped["state"], "stopping");
    let canceled = folder.run(&["status", path], true);
    assert_eq!(canceled["state"], "canceled");
    assert!(canceled["solverPid"].is_null());
    assert!(!run.join("result.pending").exists());
    #[cfg(windows)]
    {
        let escaped_path = path.replace('\'', "''");
        let script = format!(
            r#"$ErrorActionPreference='Stop'
            $live = Get-CimInstance Win32_Process -Filter "Name='litzsim.exe'" |
                Where-Object {{ $_.CommandLine -and $_.CommandLine.IndexOf('{escaped_path}', [StringComparison]::OrdinalIgnoreCase) -ge 0 }}
            if ($live) {{ throw 'A process for the canceled run is still alive' }}"#
        );
        let result = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[test]
fn queued_single_prunes_on_stop_and_owner_eof_without_solver_permission() {
    use std::fs;
    for stop in [true, false] {
        let folder = TestDirectory::new("queued-stop");
        let root = folder.0.join("runs/rc");
        for second in 0..=10 {
            let id = format!("20000101-0000{second:02}");
            let dir = root.join(&id);
            fs::create_dir_all(&dir).unwrap();
            let status = json!({ "runId":id, "circuit":"rc.litzsim", "startedAt":second,
                "revision":"old", "state":"canceled", "simulatedTime":0, "stopTime":1,
                "solverPid":null });
            fs::write(dir.join("status.json"), status.to_string()).unwrap();
            fs::File::create_new(dir.join("status.lock")).unwrap();
            if second == 0 {
                fs::File::create_new(dir.join("pinned")).unwrap();
            }
        }
        let (run, gate, mut supervisor) = reserved_supervisor(&folder, true);
        drop(gate);
        // The owner's pipe stays open but never grants a solver slot.
        let path = run.to_str().unwrap();
        if stop {
            assert_eq!(folder.run(&["stop", path], true)["state"], "stopping");
        }
        drop(supervisor.stdin.take());
        assert!(supervisor.wait().unwrap().success());
        let canceled = folder.run(&["status", path], true);
        assert_eq!(canceled["state"], "canceled");
        assert_eq!(canceled["ownerClosed"] == true, !stop, "{canceled}");
        assert!(canceled["solverPid"].is_null());
        let list = folder.run(&["runs", "."], true);
        let runs = list["runs"].as_array().unwrap();
        assert_eq!(runs.iter().filter(|r| r["pinned"] == false).count(), 10);
        assert!(
            runs.iter()
                .any(|r| r["runId"] == "20000101-000000" && r["pinned"] == true)
        );
        assert!(!root.join("20000101-000001").exists());
    }
}

/// Ends the supervisor of a solver and waits until the solver is gone too.
#[cfg(windows)]
fn kill_supervisor(solver: u64) {
    let powershell = format!(
        r"$ErrorActionPreference='Stop'
            $worker = Get-Process -Id {solver}
            $null = $worker.Handle
            $entry = Get-CimInstance Win32_Process -Filter 'ProcessId={solver}'
            $owner = Get-CimInstance Win32_Process -Filter ('ProcessId=' + $entry.ParentProcessId)
            if ($owner.CommandLine -notmatch '\s_supervise\s') {{ throw 'Unexpected solver parent' }}
            Stop-Process -Id $entry.ParentProcessId -Force
            if (!$worker.WaitForExit(10000)) {{ throw 'Solver survived supervisor exit' }}"
    );
    let result = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &powershell])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[cfg(windows)]
#[test]
fn status_and_stop_report_failure_after_the_supervisor_is_killed() {
    use std::time::{Duration, Instant};

    let folder = TestDirectory::new("supervisor-killed");
    write_long_rc(&folder);
    let mut recovered = Vec::new();
    for operation in ["status", "stop"] {
        let started = folder.run(&["start", "long.litzsim"], true);
        let path = started["runDirectory"].as_str().unwrap();
        let deadline = Instant::now() + SOLVER_WAIT_TIMEOUT;
        let solver = loop {
            let status = folder.run(&["status", path], true);
            assert_eq!(status["state"], "running");
            if let Some(pid) = status["solverPid"].as_u64()
                && status["writtenTime"].as_f64().is_some()
            {
                break pid;
            }
            assert!(Instant::now() < deadline, "{status}");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(PathBuf::from(path).join("result.pending").is_file());
        kill_supervisor(solver);
        let settled = folder.run(&[operation, path], true);
        assert!(!PathBuf::from(path).join("result.pending").exists());
        assert!(!PathBuf::from(path).join("result.pending.init").exists());
        assert!(settled.get("writtenTime").is_none(), "{settled}");
        recovered.push(settled);
    }
    for status in recovered {
        assert_eq!(status["state"], "failed", "{status}");
        assert_eq!(status["error"]["code"], "supervisorExited", "{status}");
    }
}

fn wave_request(
    directory: &TestDirectory,
    run: &str,
    ok: bool,
    from: &str,
    to: &str,
    pixels: &str,
) -> Value {
    directory.run(
        &[
            "wave",
            run,
            "--channel",
            "L1_A",
            "--channel",
            "VC_V",
            "--from",
            from,
            "--to",
            to,
            "--pixels",
            pixels,
        ],
        ok,
    )
}

#[test]
fn long_run_snapshots_and_releases_the_directory_after_stop() {
    use std::time::{Duration, Instant};
    let folder = TestDirectory::new("long-run");
    let circuit = folder.0.join("source.litzsim");
    let rc = include_bytes!("../../../examples/rc.litzsim");
    let mut long: Value = serde_json::from_slice(rc).unwrap();
    long["simulation"]["stopTime_s"] = json!(100_000.0);
    long["simulation"]["outputStep_s"] = json!(1.0);
    std::fs::write(&circuit, long.to_string()).unwrap();
    let limit = Duration::from_secs(10);

    let t = Instant::now();
    let started = folder.run(&["start", "source.litzsim"], true);
    let start_time = t.elapsed();
    assert!(start_time < limit);
    let run = started["runDirectory"].as_str().unwrap();
    assert_eq!(started["state"], "running");
    let snapshot = PathBuf::from(run).join("circuit.litzsim");
    let old = litzsim_core::circuit::open(&snapshot).unwrap();
    assert_eq!(started["revision"], old.revision);

    std::fs::write(&circuit, rc).unwrap();
    let rejected = folder.run(&["start", "source.litzsim"], false);
    assert_eq!(rejected["error"]["code"], "runInProgress");
    let kept = folder.run(&["delete", run], false);
    assert_eq!(kept["error"]["code"], "runInProgress");
    let deadline = Instant::now() + SOLVER_WAIT_TIMEOUT;
    let (running, status_time) = loop {
        let t = Instant::now();
        let status = folder.run(&["status", run], true);
        let elapsed = t.elapsed();
        assert!(elapsed < limit);
        assert_eq!(status["state"], "running", "{status}");
        if status["writtenTime"]
            .as_f64()
            .is_some_and(|time| time > 0.0)
        {
            break (status, elapsed);
        }
        assert!(
            Instant::now() < deadline,
            "waiting for writtenTime: {status}"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(running["stopTime"], 100_000.0);
    assert!(running["simulatedTime"].as_f64().unwrap() > 0.0);
    let written = running["writtenTime"].as_f64().unwrap();
    assert!(written > 0.0 && written <= running["simulatedTime"].as_f64().unwrap());
    let wave = |to: f64| {
        folder.run(
            &[
                "wave",
                run,
                "--channel",
                "VC_V",
                "--from",
                "0",
                "--to",
                &to.to_string(),
                "--pixels",
                "40",
            ],
            true,
        )
    };
    let live_wave = wave(written);
    assert_eq!(live_wave["complete"], false, "{live_wave}");
    assert!(live_wave["writtenTime"].as_f64().unwrap() >= written);
    assert!(
        !live_wave["channels"][0]["points"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let measure = |to: f64| {
        folder.run(
            &[
                "measure",
                run,
                "--channel",
                "VC_V",
                "--from",
                "0",
                "--to",
                &to.to_string(),
            ],
            true,
        )
    };
    let live_measure = measure(written);
    assert_eq!(live_measure["complete"], false, "{live_measure}");
    assert_eq!(
        litzsim_core::circuit::open(&snapshot).unwrap().revision,
        old.revision
    );

    let t = Instant::now();
    let stopping = folder.run(&["stop", run], true);
    let stop_time = t.elapsed();
    assert!(stop_time < limit);
    assert_eq!(stopping["state"], "stopping");
    let canceled = terminal(&folder, run, "canceled");
    assert_eq!(canceled["solverPid"], running["solverPid"]);
    assert_eq!(canceled["build"]["version"], litzsim_core::VERSION);
    assert_eq!(
        canceled["integrationStep"],
        json!({"requested_s":1e-5,"applied_s":1e-5})
    );
    // Publishing Stopping under the status lock freezes the last published
    // boundary, even if the worker writes more bytes before it exits.
    assert_eq!(
        canceled["writtenTime"], stopping["writtenTime"],
        "the stop receipt and canceled status must report the same published boundary"
    );
    let retained_time = canceled["writtenTime"].as_f64().unwrap();
    assert!(retained_time >= live_wave["writtenTime"].as_f64().unwrap());
    assert!(retained_time >= live_measure["writtenTime"].as_f64().unwrap());
    assert!(
        canceled["simulatedTime"].as_f64().unwrap() >= running["simulatedTime"].as_f64().unwrap()
    );
    let retained_wave = wave(retained_time);
    assert_eq!(retained_wave["writtenTime"], retained_time);
    assert_eq!(retained_wave["complete"], false);
    let plot = folder.run(&["plot", run, "stopped.svg", "--channels", "VC_V"], true);
    assert_eq!(plot["complete"], false);
    assert_eq!(plot["timeRange"], json!([0.0, retained_time]));
    assert_eq!(plot["writtenTime"], retained_time);
    assert_eq!(plot["warnings"][0]["code"], "partialWaveform");
    let retained_measure = measure(written);
    assert_eq!(retained_measure["channels"], live_measure["channels"]);
    assert_eq!(retained_measure["writtenTime"], retained_time);
    assert_eq!(retained_measure["complete"], false);
    let summary = folder.run(&["runs", "source.litzsim"], true);
    let stopped = &summary["runs"][0];
    assert_eq!(stopped["runId"], canceled["runId"]);
    assert_eq!(stopped["state"], "canceled");
    assert_eq!(stopped["writtenTime"], retained_time);
    assert_eq!(stopped["timeRange"], json!([0.0, retained_time]));
    let result = litzsim_core::waves::read(&PathBuf::from(run).join("result.litzwave")).unwrap();
    assert_eq!(
        result.rows().len(),
        stopped["rows"].as_u64().unwrap() as usize
    );
    assert_eq!(result.rows().last().unwrap()[0], retained_time);
    let channel = result
        .channels()
        .iter()
        .position(|channel| channel.name == "VC_V")
        .unwrap();
    for response in [&live_wave, &retained_wave] {
        let points = response["channels"][0]["points"].as_array().unwrap();
        for point in points {
            // Wave may include an extra neighbor when a later row establishes
            // a peak at the query edge. Each displayed point must still be
            // the same original row in the sealed file.
            let index = point["row"].as_u64().unwrap() as usize;
            let row = result.rows().nth(index).unwrap();
            assert_eq!(point["t_s"], row[0]);
            assert_eq!(point["value"], row[channel]);
        }
    }
    let tail = retained_wave["channels"][0]["points"].as_array().unwrap();
    let last = tail.last().unwrap();
    assert_eq!(
        last["row"].as_u64().unwrap() as usize,
        result.rows().len() - 1
    );
    assert_eq!(last["t_s"], retained_time);
    assert!(!PathBuf::from(run).join("result.pending").exists());
    assert!(!PathBuf::from(run).join("result.pending.init").exists());
    assert!(!Path::new(run).join("end-state.json").exists());
    assert_eq!(
        folder.run(&["apply-end-state", "source.litzsim", run], false)["error"]["reason"],
        "canceled"
    );

    let next = folder.run(&["start", "source.litzsim"], true);
    assert_ne!(next["runId"], started["runId"]);
    let next_dir = next["runDirectory"].as_str().unwrap();
    terminal(&folder, next_dir, "completed");
    let after_completion = folder.run(&["start", "source.litzsim"], true);
    terminal(
        &folder,
        after_completion["runDirectory"].as_str().unwrap(),
        "completed",
    );
    eprintln!("long-run CLI start {start_time:?}, status {status_time:?}, stop {stop_time:?}");
}

#[test]
fn plot_accepts_decimal_recording_boundaries() {
    let folder = TestDirectory::new("plot-boundaries");
    let mut rc: Value = serde_json::from_str(include_str!("../../../examples/rc.litzsim")).unwrap();
    rc["simulation"]["timeStep_s"] = json!(1.1e-6);
    rc["simulation"]["outputStep_s"] = json!(1.1e-6);
    rc["simulation"]["outputStart_s"] = json!(1.21e-5);
    std::fs::write(folder.0.join("rc.litzsim"), rc.to_string()).unwrap();
    folder.run(&["run", "rc.litzsim", "out.litzwave"], true);
    let plot = ["plot", "out.litzwave", "out.svg", "--panel", "VC_V"];
    let export = |args: &[&str], ok| folder.run(&[&plot[..], args].concat(), ok);
    export(&["--from", "1.21e-05"], true);
    export(&["--to", "0.005000000000000001"], true);
    export(&["--from", "1.20e-05"], false);
    export(&["--to", "0.00501"], false);
    export(&["--from", "0.004", "--to", "0.003"], false);
}

#[test]
fn managed_buck_wave_matches_the_original_rows_and_failed_runs_have_no_wave() {
    let folder = TestDirectory::new("managed-buck");
    let mut buck: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
    buck["parts"]["L1"]["record"] = json!({"current": true});
    std::fs::write(folder.0.join("buck.litzsim"), buck.to_string()).unwrap();
    let started = folder.run(&["start", "buck.litzsim"], true);
    let run = started["runDirectory"].as_str().unwrap();
    let completed = terminal(&folder, run, "completed");
    assert_eq!(completed["simulatedTime"], completed["stopTime"]);
    assert_eq!(completed["writtenTime"], completed["stopTime"]);
    let result = PathBuf::from(run).join("result.litzwave");
    // The waveform file itself gives the same view as its run folder.
    let completed_view = wave_request(&folder, run, true, "0", "0.001", "40");
    assert_eq!(completed_view["complete"], true);
    assert_eq!(completed_view["writtenTime"], completed["stopTime"]);
    assert_eq!(
        wave_request(&folder, result.to_str().unwrap(), true, "0", "0.001", "40"),
        completed_view
    );
    let plot = folder.run(
        &[
            "plot",
            run,
            "buck.svg",
            "--panel",
            "VC_V,L1_A",
            "--panel",
            "PWM_out",
        ],
        true,
    );
    assert_eq!(plot["runId"], completed["runId"]);
    assert_eq!(plot["complete"], true);
    assert_eq!(plot["panels"], json!([["VC_V", "L1_A"], ["PWM_out"]]));
    assert_eq!(plot["timeRange"], completed_view["timeRange"]);
    let out = folder.0.join("buck.svg");
    let svg = std::fs::read_to_string(&out).unwrap();
    assert_eq!(plot["bytes"], svg.len());
    assert!(svg.contains("buck.litzsim") && svg.contains(completed["runId"].as_str().unwrap()));
    assert!(svg.contains(">VC_V (V)</text>") && svg.contains(">L1_A (A)</text>"));
    assert!(svg.contains(">PWM_out</text>") && svg.contains(">1 ms</text>"));
    assert_eq!(svg.matches("<polyline").count(), 3);
    assert_eq!(svg.matches("translate(").count(), 2);
    let file = result.to_str().unwrap();
    // Only the two limits of the PWM edge are visible. Voltage is continuous.
    folder.run(
        &[
            "plot", file, "edge.svg", "--panel", "VC_V", "--panel", "PWM_out", "--from",
            "49.99e-6", "--to", "50.01e-6",
        ],
        true,
    );
    let edge = std::fs::read_to_string(folder.0.join("edge.svg")).unwrap();
    let (voltage, gate) = edge.split_once(">PWM_out</text>").unwrap();
    assert!(voltage.contains("<circle "));
    assert!(gate.contains("<polyline "));
    let zoom = folder.run(
        &[
            "plot",
            file,
            "buck.svg",
            "--channels",
            "PWM_out",
            "--to",
            "4e-5",
        ],
        true,
    );
    assert_eq!(zoom["timeRange"], json!([0.0, 4e-5]));
    let zoom_svg = std::fs::read_to_string(&out).unwrap();
    // All visible rows have gate = 1, so the padded Y axis is 0.9 to 1.1.
    assert!(zoom_svg.contains(">900m</text>") && zoom_svg.contains(">1.1</text>"));
    assert_eq!(zoom_svg.matches("<polyline").count(), 1);
    for args in [
        &["--panel", "VC_V", "--channels", "L1_A"][..],
        &["--panel", "VC_V,VC_V"],
        &["--panel", "missing"],
        &["--panel", "VC_V", "--from", "NaN"],
        &["--panel", "VC_V", "--to", "2"],
    ] {
        folder.run(&[&["plot", file, "buck.svg"][..], args].concat(), false);
    }
    folder.run(&["plot", file, "buck.png", "--panel", "VC_V"], false);
    assert_eq!(std::fs::read_to_string(out).unwrap(), zoom_svg);
    let wave = litzsim_core::waves::read(&result).unwrap();
    let rows: Vec<_> = wave.rows().collect();
    let peak = (0..rows.len())
        .max_by(|&a, &b| rows[a][1].total_cmp(&rows[b][1]))
        .unwrap();
    for (from, to, pixels) in [(0, rows.len() - 1, "80"), (peak - 20, peak + 20, "5")] {
        let (from_time, to_time) = (rows[from][0], rows[to][0]);
        let envelope = wave_request(
            &folder,
            run,
            true,
            &from_time.to_string(),
            &to_time.to_string(),
            pixels,
        );
        assert_eq!(envelope["timeRange"], json!([from_time, to_time]));
        for (channel, column, name, unit) in [(0, 1, "L1_A", "A"), (1, 2, "VC_V", "V")] {
            let series = &envelope["channels"][channel];
            assert_eq!(series["name"], name);
            assert_eq!(series["unit"], unit);
            let mut points = Vec::new();
            for point in series["points"].as_array().unwrap() {
                let row = point["row"].as_u64().unwrap() as usize;
                assert!((from..=to).contains(&row));
                assert_eq!(point["t_s"], rows[row][0]);
                assert_eq!(point["value"], rows[row][column]);
                points.push(row);
            }
            assert!(points.windows(2).all(|pair| pair[0] < pair[1]));
            let bucket_width = (to_time - from_time) / pixels.parse::<f64>().unwrap();
            let extrema = |low: f64, high: f64, last_bucket: bool| {
                let indices = (from..=to).filter(|&row| {
                    rows[row][0] >= low
                        && (rows[row][0] < high || last_bucket && rows[row][0] == high)
                });
                let min = indices
                    .clone()
                    .min_by(|&a, &b| rows[a][column].total_cmp(&rows[b][column]));
                let max = indices.max_by(|&a, &b| rows[a][column].total_cmp(&rows[b][column]));
                (min, max)
            };
            let (min, max) = extrema(from_time, to_time, true);
            assert_eq!(series["minimum"], rows[min.unwrap()][column]);
            assert_eq!(series["maximum"], rows[max.unwrap()][column]);
            let bins = pixels.parse::<u32>().unwrap();
            for bucket in 0..bins {
                let low = from_time + f64::from(bucket) * bucket_width;
                let high = from_time + f64::from(bucket + 1) * bucket_width;
                let (min, max) = extrema(low, high, bucket + 1 == bins);
                for index in [min, max].into_iter().flatten() {
                    assert!(
                        points
                            .iter()
                            .any(|&point| rows[point][column] == rows[index][column]),
                        "missing extremum for {name} in bucket {bucket}: row {index}"
                    );
                }
            }
            if column == 1 {
                // The current peak sits on a switching edge, recorded as left and
                // right limit rows at one time with the same (continuous) value.
                let tops: Vec<_> = (from..=to)
                    .filter(|&row| rows[row][column] == rows[peak][column])
                    .collect();
                assert!(tops.iter().all(|&row| rows[row][0] == rows[peak][0]));
                assert!(tops.len() <= 2);
                let (first, last) = (tops[0], *tops.last().unwrap());
                assert!((first - 1..=last + 1).all(|row| points.contains(&row)));
            }
        }
    }

    // Cursor rows and interval statistics, against the rows joined by lines.
    let cursors = [rows[peak][0] - 3.3e-7, rows[rows.len() / 2][0] + 1.0e-8];
    let (a, b) = (cursors[0].min(cursors[1]), cursors[0].max(cursors[1]));
    let measure = |input| {
        folder.run(
            &[
                "measure",
                input,
                "--channel",
                "L1_A",
                "--channel",
                "VC_V",
                "--from",
                &a.to_string(),
                "--to",
                &b.to_string(),
            ],
            true,
        )
    };
    let measured = measure(run);
    let direct = folder.run(&["run", "buck.litzsim", "buck output.litzwave"], true);
    assert_eq!(direct["waveFile"], "buck output.litzwave");
    assert_eq!(measured, measure(direct["waveFile"].as_str().unwrap()));
    assert_eq!(measured["timeRange"], json!([a, b]));
    assert_eq!(measured["deltaTime_s"], b - a);
    assert_eq!(measured["frequency_Hz"], 1.0 / (b - a));
    assert!(measured.get("fundamentalFrequency_Hz").is_none());
    assert!(measured.get("ratio").is_none());
    assert!(measured["channels"][0].get("fundamental").is_none());
    let tone = folder.run(
        &[
            "measure",
            run,
            "--channel",
            "L1_A",
            "--channel",
            "VC_V",
            "--from",
            "0",
            "--to",
            "0.001",
            "--frequency-hz",
            "2000",
        ],
        true,
    );
    assert_eq!(tone["frequency_Hz"], 1000.0);
    assert_eq!(tone["fundamentalFrequency_Hz"], 2000.0);
    assert!(tone["channels"][0]["fundamental"]["re"].is_number());
    assert!(tone["channels"][1]["fundamental"]["im"].is_number());
    assert!(tone["ratio"]["gain_dB"].is_number());
    assert!(tone["ratio"]["phase_deg"].is_number());
    // Nearest row; of two rows at one (edge) time, the one on the cursor's side,
    // and the left limit when the cursor is exactly on the edge.
    let nearest = |t: f64| {
        (0..rows.len())
            .min_by(|&x, &y| {
                (rows[x][0] - t)
                    .abs()
                    .total_cmp(&(rows[y][0] - t).abs())
                    .then(if rows[x][0] < t { y.cmp(&x) } else { x.cmp(&y) })
            })
            .unwrap()
    };
    for (channel, column) in [(0, 1), (1, 2)] {
        let stats = &measured["channels"][channel];
        assert_eq!(
            stats["delta"].as_f64().unwrap(),
            stats["to"]["value"].as_f64().unwrap() - stats["from"]["value"].as_f64().unwrap()
        );
        for (cursor, time) in [("from", a), ("to", b)] {
            let row = nearest(time);
            assert_eq!(stats[cursor]["row"], row);
            assert_eq!(stats[cursor]["t_s"], rows[row][0]);
            assert_eq!(stats[cursor]["value"], rows[row][column]);
        }
        let lerp = |t: f64| {
            let i = rows.iter().position(|row| row[0] > t).unwrap();
            let (p, q) = (rows[i - 1], rows[i]);
            p[column] + (q[column] - p[column]) * (t - p[0]) / (q[0] - p[0])
        };
        // Fine trapezoids of the joined lines converge on the exact integrals.
        let steps = 400_000;
        let (mut area, mut square) = (0.0, 0.0);
        for k in 0..steps {
            let (t0, t1) = (
                a + (b - a) * k as f64 / steps as f64,
                a + (b - a) * (k + 1) as f64 / steps as f64,
            );
            let (v0, v1) = (lerp(t0), lerp(t1));
            area += (t1 - t0) * (v0 + v1) / 2.0;
            square += (t1 - t0) * (v0 * v0 + v1 * v1) / 2.0;
        }
        let average = area / (b - a);
        let rms = (square / (b - a)).sqrt();
        let scale = rows.iter().map(|row| row[column].abs()).fold(0.0, f64::max);
        assert!((stats["average"].as_f64().unwrap() - average).abs() < 1e-6 * scale);
        assert!((stats["rms"].as_f64().unwrap() - rms).abs() < 1e-4 * scale);
        let inside = rows.iter().filter(|row| row[0] > a && row[0] < b);
        let maximum = inside
            .clone()
            .map(|row| row[column])
            .fold(lerp(a).max(lerp(b)), f64::max);
        let minimum = inside
            .map(|row| row[column])
            .fold(lerp(a).min(lerp(b)), f64::min);
        assert_eq!(stats["maximum"], maximum);
        assert_eq!(stats["minimum"], minimum);
    }
    assert_eq!(measured["channels"][0]["maximum"], rows[peak][1]);

    let mut broken = buck;
    broken["nets"]["output"]
        .as_array_mut()
        .unwrap()
        .retain(|pin| pin != "VC.p");
    std::fs::write(folder.0.join("broken.litzsim"), broken.to_string()).unwrap();
    let started = folder.run(&["start", "broken.litzsim"], true);
    let failed_dir = started["runDirectory"].as_str().unwrap();
    let failed = terminal(&folder, failed_dir, "failed");
    assert_eq!(
        folder.run(&["apply-end-state", "broken.litzsim", failed_dir], false)["error"]["reason"],
        "failed"
    );
    assert_eq!(failed["error"]["targetId"], "VC.p");
    assert_eq!(failed["build"]["version"], litzsim_core::VERSION);
    assert_eq!(
        failed["integrationStep"],
        json!({"requested_s":1e-7,"applied_s":1e-7})
    );
    assert_eq!(
        wave_request(&folder, failed_dir, false, "0", "1", "10")["error"]["code"],
        "runNotCompleted"
    );
    let failed_plot = folder.run(&["plot", failed_dir, "fail.svg", "--panel", "VC_V"], false);
    assert_eq!(failed_plot["error"]["code"], "runNotCompleted");
    // The folder's runs, newest first; only the completed one describes a result.
    let listed = folder.run(&["runs", "."], true);
    let listed = listed["runs"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["runId"], started["runId"]);
    assert_eq!(listed[0]["state"], "failed");
    assert!(listed[0].get("channels").is_none());
    assert_eq!(listed[1]["state"], "completed");
    assert_eq!(listed[1]["revision"], completed["revision"]);
    assert_eq!(listed[1]["rows"], rows.len());
    assert_eq!(
        listed[1]["timeRange"],
        json!([rows[0][0], rows[rows.len() - 1][0]])
    );
    let channel_names = |channels: &Value| {
        channels
            .as_array()
            .unwrap()
            .iter()
            .map(|channel| json!({"name":channel["name"], "unit":channel["unit"]}))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        channel_names(&listed[1]["channels"]),
        channel_names(&json!(wave.channels()[1..]))
    );
    assert!(listed[0]["startedAt"].as_f64() >= listed[1]["startedAt"].as_f64());
    assert_eq!(listed[0]["circuit"], "broken.litzsim");
    assert_eq!(listed[1]["circuit"], "buck.litzsim");
    assert_eq!(listed[1]["pinned"], false);
    let of_buck = without_comparison(folder.run(&["runs", "buck.litzsim"], true));
    assert_eq!(of_buck["runs"], json!([listed[1]]));
    let empty = TestDirectory::new("no-runs");
    assert_eq!(empty.run(&["runs", "."], true)["runs"], json!([]));

    let files = std::fs::read_dir(failed_dir).unwrap();
    assert!(files.map(|entry| entry.unwrap().file_name()).all(|name| {
        name == "status.json" || name == "status.lock" || name == "circuit.litzsim"
    }));
}

#[test]
fn folder_run_list_skips_only_the_run_with_a_damaged_waveform() {
    let folder = TestDirectory::new("folder-damaged-wave");
    let fixture = include_bytes!("../../../examples/rc.litzsim");
    let healthy = "healthy.litzsim";
    let damaged = "damaged.litzsim";
    for file in [healthy, damaged] {
        std::fs::write(folder.0.join(file), fixture).unwrap();
    }
    let healthy_run = folder.run(&["start", healthy], true);
    let damaged_run = folder.run(&["start", damaged], true);
    for run in [&healthy_run, &damaged_run] {
        terminal(&folder, run["runDirectory"].as_str().unwrap(), "completed");
    }
    let complete = folder.run(&["runs", "."], true);
    assert_eq!(complete["runs"].as_array().unwrap().len(), 2);
    let listed = folder.run(&["runs", healthy], true);
    let expected = without_comparison(listed.clone());
    assert_eq!(expected["runs"][0]["runId"], healthy_run["runId"]);
    assert!(
        !expected["runs"][0]["channels"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let waveform = Path::new(damaged_run["runDirectory"].as_str().unwrap()).join("result.litzwave");
    let check_result = |code: &str| {
        assert_eq!(folder.run(&["runs", healthy], true), listed);
        let circuit = folder.run(&["runs", damaged], true);
        let run = &circuit["runs"][0];
        assert_eq!(run["runId"], damaged_run["runId"]);
        assert_eq!(run["state"], "completed");
        assert_eq!(
            run["resultError"],
            json!({"code":code, "target":"result.litzwave"})
        );
        for field in ["rows", "timeRange", "channels"] {
            assert!(run.get(field).is_none());
        }
        assert_eq!(folder.run(&["runs", "."], true), expected);
    };
    for bytes in [b"L".as_slice(), b"invalid!".as_slice()] {
        std::fs::write(&waveform, bytes).unwrap();
        check_result("damaged");
    }
    std::fs::remove_file(waveform).unwrap();
    check_result("missing");

    // A new run of that same circuit still has a waveform and the previous snapshot.
    let next = folder.run(&["start", damaged], true);
    terminal(&folder, next["runDirectory"].as_str().unwrap(), "completed");
    let circuit = folder.run(&["runs", damaged], true);
    let runs = circuit["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0]["runId"], next["runId"]);
    assert_eq!(runs[0]["previous"]["runId"], damaged_run["runId"]);
    assert_eq!(runs[0]["previous"]["changes"], json!([]));
    assert_eq!(runs[1]["resultError"]["code"], "missing");
    for field in ["rows", "timeRange", "channels"] {
        assert_eq!(runs[0][field], listed["runs"][0][field]);
    }
}

#[test]
fn live_wave_and_measure_match_final_result_and_ignore_partial_trailing_rows() {
    let folder = TestDirectory::new("live-wave");
    let mut buck: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
    buck["parts"]["L1"]["record"] = json!({"current": true});
    let stop_time = buck["simulation"]["stopTime_s"].as_f64().unwrap();
    let output_start = stop_time / 3.0;
    buck["simulation"]["outputStart_s"] = json!(output_start);
    std::fs::write(folder.0.join("buck.litzsim"), buck.to_string()).unwrap();

    let started = folder.run(&["start", "buck.litzsim"], true);
    let run = started["runDirectory"].as_str().unwrap();
    let completed = terminal(&folder, run, "completed");
    assert_eq!(completed["outputStart"], output_start);
    let result_path = PathBuf::from(run).join("result.litzwave");
    let final_wave = litzsim_core::waves::read(&result_path).unwrap();
    let final_rows: Vec<_> = final_wave.rows().collect();
    let first_time = final_rows[0][0];
    assert!(first_time >= output_start);

    // Publish prefixes from the real result on demand so the reader can observe
    // both boundaries regardless of how quickly the solver runs.
    let edge_left = (1..final_rows.len() - 1)
        .find(|&row| final_rows[row][0] == final_rows[row + 1][0])
        .expect("buck waveform has a switching discontinuity pair");
    let edge_right = edge_left + 1;
    let edge_time = final_rows[edge_left][0];
    let flushed_time = final_rows[edge_left - 1][0];
    assert!(flushed_time < edge_time);

    let run_id = "20000101-000000";
    let partial_run = folder.0.join("runs/partial").join(run_id);
    std::fs::create_dir_all(&partial_run).unwrap();
    let active_lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(
            folder
                .0
                .join("runs/partial")
                .join("partial.litzsim.active.lock"),
        )
        .unwrap();
    active_lock.lock().unwrap();
    std::fs::File::create_new(partial_run.join("status.lock")).unwrap();
    let publish_status = |state: &str, written: f64| {
        std::fs::write(
            partial_run.join("status.json"),
            json!({
                "runId": run_id,
                "circuit": "partial.litzsim", "startedAt": 0,
                "revision": "fixture",
                "state": state,
                "simulatedTime": written,
                "writtenTime": written,
                "stopTime": stop_time,
                "outputStart": output_start,
                "solverPid": null,
            })
            .to_string(),
        )
        .unwrap();
    };
    let full_bytes = std::fs::read(&result_path).unwrap();
    let header_len = 20 + u32::from_le_bytes(full_bytes[16..20].try_into().unwrap()) as usize;
    let row_bytes = final_wave.channels().len() * 8;
    // File ends right after `edge_left` (missing `edge_right`) plus 7 partial bytes.
    let mut split_bytes = full_bytes[..header_len + (edge_left + 1) * row_bytes + 7].to_vec();
    split_bytes[8..16].copy_from_slice(&0u64.to_le_bytes());
    let pending = partial_run.join("result.pending");
    std::fs::write(&pending, &split_bytes).unwrap();
    publish_status("running", flushed_time);

    let live_plot = folder.run(
        &[
            "plot",
            partial_run.to_str().unwrap(),
            "live.svg",
            "--panel",
            "VC_V",
        ],
        true,
    );
    assert_eq!(live_plot["timeRange"], json!([first_time, flushed_time]));
    assert_eq!(live_plot["complete"], false);

    let (mut serve, mut input, mut output) = folder.serve();
    let mut serve_wave = |from: f64, to: f64, pixels: u32| -> Value {
        let request = json!({
            "op": "wave",
            "runId": run_id,
            "directory": folder.0,
            "channels": ["L1_A", "VC_V"],
            "from_s": from,
            "to_s": to,
            "pixels": pixels,
        });
        writeln!(input, "{request}").unwrap();
        let mut response = String::new();
        output.read_line(&mut response).unwrap();
        let response: Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["ok"], true, "{response}");
        response
    };

    let partial_dir = partial_run.to_str().unwrap();
    let live_status = folder.run(&["status", partial_dir], true);
    assert_eq!(live_status["state"], "running");
    assert_eq!(live_status["outputStart"], output_start);
    let partial_view = wave_request(
        &folder,
        partial_dir,
        true,
        "0",
        &stop_time.to_string(),
        "40",
    );
    assert_eq!(partial_view["complete"], false, "{partial_view}");
    assert_eq!(partial_view["writtenTime"], flushed_time);
    let first_served = serve_wave(0.0, stop_time, 40);
    assert_eq!(first_served["complete"], false, "{first_served}");
    assert_eq!(first_served["writtenTime"], flushed_time);
    assert_eq!(first_served["channels"], partial_view["channels"]);
    for (channel, column) in [(0, 1), (1, 2)] {
        let points = partial_view["channels"][channel]["points"]
            .as_array()
            .unwrap();
        assert!(!points.is_empty());
        for point in points {
            let row = point["row"].as_u64().unwrap() as usize;
            assert!(row < edge_left, "exposed split discontinuity row: {row}");
            assert_eq!(point["t_s"], final_rows[row][0]);
            assert_eq!(point["value"], final_rows[row][column]);
        }
    }
    let inner_to = (first_time + (flushed_time - first_time) * 0.9).to_string();
    let inner_view = wave_request(&folder, partial_dir, true, "0", &inner_to, "40");
    let final_inner = wave_request(
        &folder,
        result_path.to_str().unwrap(),
        true,
        "0",
        &inner_to,
        "40",
    );
    assert_eq!(inner_view["complete"], false);
    assert_eq!(inner_view["channels"], final_inner["channels"]);

    let at_split_edge = wave_request(
        &folder,
        partial_dir,
        true,
        &edge_time.to_string(),
        &edge_time.to_string(),
        "10",
    );
    assert_eq!(at_split_edge["complete"], false);
    assert_eq!(at_split_edge["writtenTime"], flushed_time);
    assert!(
        at_split_edge["channels"][0]["points"]
            .as_array()
            .unwrap()
            .is_empty(),
        "split discontinuity pair must not appear before flush finishes: {at_split_edge}"
    );
    let listed_partial = folder.run(&["runs", "."], true);
    let listed_entry = listed_partial["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["runId"] == run_id)
        .unwrap();
    assert_eq!(listed_entry["state"], "running");
    assert_eq!(listed_entry["channels"][0]["name"], "L1_A");
    assert_eq!(listed_entry["channels"][1]["name"], "VC_V");
    assert_eq!(listed_entry["rows"], edge_left);
    assert_eq!(listed_entry["outputStart"], output_start);
    assert_eq!(listed_entry["timeRange"][0], first_time);
    assert_eq!(listed_entry["timeRange"][1], flushed_time);

    let partial_measured = folder.run(
        &[
            "measure",
            partial_dir,
            "--channel",
            "L1_A",
            "--channel",
            "VC_V",
            "--from",
            "0",
            "--to",
            &flushed_time.to_string(),
        ],
        true,
    );
    assert_eq!(partial_measured["complete"], false, "{partial_measured}");
    assert_eq!(partial_measured["writtenTime"], flushed_time);
    let exact_measured = folder.run(
        &[
            "measure",
            result_path.to_str().unwrap(),
            "--channel",
            "L1_A",
            "--channel",
            "VC_V",
            "--from",
            "0",
            "--to",
            &flushed_time.to_string(),
        ],
        true,
    );
    assert_eq!(partial_measured["channels"], exact_measured["channels"]);

    // Once `edge_right` is written and `status.writtenTime` advances to `edge_time`, both rows appear.
    let mut pair_bytes = full_bytes[..header_len + (edge_right + 1) * row_bytes + 5].to_vec();
    pair_bytes[8..16].copy_from_slice(&0u64.to_le_bytes());
    std::fs::write(&pending, &pair_bytes).unwrap();
    publish_status("running", edge_time);
    let at_complete_edge = wave_request(
        &folder,
        partial_dir,
        true,
        &edge_time.to_string(),
        &edge_time.to_string(),
        "10",
    );
    let final_edge = wave_request(
        &folder,
        result_path.to_str().unwrap(),
        true,
        &edge_time.to_string(),
        &edge_time.to_string(),
        "10",
    );
    assert_eq!(at_complete_edge["writtenTime"], edge_time);
    assert_eq!(at_complete_edge["channels"], final_edge["channels"]);
    let second_served = serve_wave(edge_time, edge_time, 10);
    assert_eq!(second_served["complete"], false, "{second_served}");
    assert_eq!(second_served["writtenTime"], edge_time);
    assert_eq!(second_served["channels"], final_edge["channels"]);

    // The same serve session must switch from the live cache to the sealed file.
    std::fs::copy(&result_path, partial_run.join("result.litzwave")).unwrap();
    std::fs::remove_file(pending).unwrap();
    publish_status("completed", stop_time);
    drop(active_lock);
    let final_served = serve_wave(0.0, stop_time, 40);
    assert_eq!(final_served["complete"], true, "{final_served}");
    assert_eq!(final_served["writtenTime"], stop_time);
    let final_view = wave_request(
        &folder,
        result_path.to_str().unwrap(),
        true,
        "0",
        &stop_time.to_string(),
        "40",
    );
    assert_eq!(final_served["channels"], final_view["channels"]);
    drop(input);
    assert!(serve.wait().unwrap().success());
}

#[test]
fn serve_reads_a_waveform_file_again_after_it_is_replaced() {
    let folder = TestDirectory::new("serve-wave-file");
    let mut circuit: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    std::fs::write(folder.0.join("rc.litzsim"), circuit.to_string()).unwrap();
    circuit["parts"]["V1"]["parameters"]["voltage_V"] = json!(10.0);
    std::fs::write(folder.0.join("rc-10v.litzsim"), circuit.to_string()).unwrap();
    folder.run(&["run", "rc.litzsim", "shown.litzwave"], true);
    folder.run(&["run", "rc-10v.litzsim", "other.litzwave"], true);
    let shown = folder.0.join("shown.litzwave");
    let fresh = |file: &str| {
        let args = [
            "measure",
            file,
            "--channel",
            "VC_V",
            "--from",
            "0",
            "--to",
            "0.005",
        ];
        folder.run(&args, true)["channels"].clone()
    };
    let (first, second) = (fresh("shown.litzwave"), fresh("other.litzwave"));
    assert_ne!(first, second);

    let (mut serve, mut input, mut output) = folder.serve();
    let mut request = |json: Value| -> Value {
        writeln!(input, "{json}").unwrap();
        let mut response = String::new();
        output.read_line(&mut response).unwrap();
        serde_json::from_str(&response).unwrap()
    };
    let measure = json!({
        "op": "measure", "waveFile": shown, "channels": ["VC_V"], "from_s": 0.0, "to_s": 0.005,
    });
    let wave = json!({
        "op": "wave", "waveFile": shown, "channels": ["VC_V"], "from_s": 0.0, "to_s": 0.005, "pixels": 4,
    });
    assert_eq!(request(measure.clone())["channels"], first);
    let mut tone = measure.clone();
    tone["fundamentalFrequency_Hz"] = json!(1000.0);
    let response = request(tone.clone());
    assert!(response["channels"][0]["fundamental"]["im"].is_number());
    assert!(response.get("ratio").is_none());
    tone["to_s"] = json!(0.006);
    let partial = request(tone);
    assert_eq!(partial["fundamentalReason"], "incompleteWindow");
    assert_eq!(
        partial["channels"][0].get("fundamental"),
        Some(&Value::Null)
    );
    assert_eq!(partial["channels"][0]["average"], first[0]["average"]);
    let before = request(wave.clone());
    assert_eq!(before["ok"], true, "{before}");
    // The same session is asked again and answers from memory.
    assert_eq!(request(measure.clone())["channels"], first);

    // Another result takes the place of the file the session has read.
    std::fs::copy(folder.0.join("other.litzwave"), &shown).unwrap();
    assert_eq!(request(measure.clone())["channels"], second);
    let after = request(wave);
    assert_eq!(after["ok"], true, "{after}");
    assert_ne!(after["channels"], before["channels"]);

    // A replaced file that is no waveform is refused, not answered from memory.
    std::fs::write(&shown, b"not a waveform").unwrap();
    assert_eq!(request(measure)["error"]["code"], "ioError");
    drop(input);
    assert!(serve.wait().unwrap().success());
}

#[test]
fn serve_owns_run_lifetime_and_checks_the_working_revision() {
    let folder = TestDirectory::new("serve-runs");
    let (mut serve, mut input, mut output) = folder.serve();
    let mut request = |json: Value| -> Value {
        writeln!(input, "{json}").unwrap();
        let mut response = String::new();
        output.read_line(&mut response).unwrap();
        serde_json::from_str(&response).unwrap()
    };
    let mut working: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    working["simulation"]["stopTime_s"] = json!(100_000.0);
    working["simulation"]["outputStep_s"] = json!(1.0);
    let inspection = request(json!({ "op": "inspect", "document": working }));
    let file = folder.0.join("rc.litzsim");
    let mut start = json!({
        "op": "start", "file": file, "document": working, "expectedRevision": "stale",
    });
    assert_eq!(request(start.clone())["error"]["code"], "revisionConflict");
    start["expectedRevision"] = inspection["revision"].clone();
    let unsaved = request(start.clone());
    assert_eq!(unsaved["error"]["code"], "ioError", "{unsaved}");
    assert!(!folder.0.join("runs").exists());
    std::fs::write(&file, include_bytes!("../../../examples/rc.litzsim")).unwrap();
    let started = request(start);
    assert_eq!(started["state"], "running", "{started}");
    let missing = request(json!({
        "op": "status", "runId": "1-2-3", "directory": folder.0,
    }));
    assert_eq!(missing["error"]["code"], "unknownRun");
    let status = request(json!({ "op": "status", "runId": started["runId"] }));
    assert_eq!(status["stopTime"], 100_000.0);
    assert_eq!(status["revision"], inspection["revision"]);
    assert_eq!(
        started["simulationRevision"],
        inspection["simulationRevision"]
    );
    assert_eq!(
        status["simulationRevision"],
        inspection["simulationRevision"]
    );
    assert_eq!(status["circuit"], "rc.litzsim");

    // Hold the single run's final publication until the sweep has saved
    // its summary. EOF must stop both before waiting for either one.
    let deadline = std::time::Instant::now() + SOLVER_WAIT_TIMEOUT;
    while request(json!({"op":"status","runId":started["runId"]}))["solverPid"].is_null() {
        assert!(std::time::Instant::now() < deadline);
    }
    let gate = std::fs::File::options()
        .read(true)
        .write(true)
        .open(folder.0.join("runs/rc/admission.lock"))
        .unwrap();
    gate.lock().unwrap();
    let other = folder.0.join("other");
    std::fs::create_dir(&other).unwrap();
    let buck = other.join("buck.litzsim");
    let source = include_bytes!("../../../examples/buck-ac-sweep.litzsim");
    std::fs::write(&buck, source).unwrap();
    let doc: Value = serde_json::from_slice(source).unwrap();
    let preview = request(json!({"op":"acSweepPreview","document":doc}));
    let sweep = request(json!({"op":"acSweepStart","document":doc,"file":buck,
        "expectedRevision":preview["revision"],
        "settings":{"blockId":"INJ","peak":0.05,"jobs":1,"to_Hz":125}}));
    let id = sweep["sweepId"].as_str().unwrap();
    loop {
        let live = request(json!({"op":"acSweepStatus","sweepId":id}));
        assert_eq!(live["done"], false, "{live}");
        assert_eq!(live["summary"]["phaseMarginStatus"], "unchecked");
        if live["event"]["simulated_s"].as_f64().unwrap() > 0. {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
    }
    drop(input);
    let summary = other.join("runs/buck/sweeps").join(format!("{id}.json"));
    while !summary.is_file() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    drop(gate);
    assert!(serve.wait().unwrap().success());
    let saved = folder.run(&["runs", "other/buck.litzsim", "--sweep", id], true);
    assert_eq!(saved["sweep"]["state"], "canceled");
    assert_eq!(saved["sweep"]["rows"], json!([]));
    let run = started["runDirectory"].as_str().unwrap();
    let canceled = folder.run(&["status", run], true);
    assert_eq!(canceled["state"], "canceled");
    assert!(!PathBuf::from(run).join("result.pending").exists());
    assert!(!PathBuf::from(run).join("metrics.pending").exists());
}

fn is_run_name(id: &str) -> bool {
    let parts: Vec<_> = id.split('-').collect();
    let digits =
        |part: &str, len: usize| part.len() == len && part.bytes().all(|b| b.is_ascii_digit());
    matches!(parts.len(), 2 | 3)
        && digits(parts[0], 8)
        && digits(parts[1], 6)
        && parts
            .get(2)
            .is_none_or(|suffix| digits(suffix, suffix.len()) && !suffix.is_empty())
}

/// A circuit's list as a folder listing gives it, which does not compare runs.
fn without_comparison(mut listed: Value) -> Value {
    for run in listed["runs"].as_array_mut().unwrap() {
        let run = run.as_object_mut().unwrap();
        run.remove("previous").unwrap();
        run.remove("case");
    }
    listed
}

#[path = "../src/runs/deletion_identity.rs"]
mod deletion_identity;

fn mark_interrupted_deletion(trash: &Path, id: &str) {
    let directory = deletion_identity::open(&trash.join("run")).unwrap();
    let identity = deletion_identity::identity(&directory).unwrap();
    std::fs::write(trash.join("litzsim-delete"), format!("{id}\n{identity}")).unwrap();
}

#[test]
fn deleting_recovery_keeps_a_different_pinned_run_and_warns() {
    use std::fs;
    let folder = TestDirectory::new("deleting-replaced");
    fs::write(
        folder.0.join("rc.litzsim"),
        include_bytes!("../../../examples/rc.litzsim"),
    )
    .unwrap();
    let id = "20261211-100001";
    let trash = folder.0.join("runs/rc").join(format!("{id}.deleting"));
    let copy = trash.join("run");
    fs::create_dir_all(&copy).unwrap();
    mark_interrupted_deletion(&trash, id);
    fs::rename(&copy, folder.0.join("interrupted")).unwrap();
    fs::create_dir(&copy).unwrap();
    let status = json!({ "runId": "20261211-100002", "circuit":"rc.litzsim", "startedAt":0, "revision": "r", "state": "completed",
        "simulatedTime": 1, "stopTime": 1, "solverPid": null })
    .to_string();
    fs::write(copy.join("status.json"), &status).unwrap();
    fs::write(copy.join("pinned"), "").unwrap();
    fs::write(copy.join("notes.csv"), "keep").unwrap();
    let output = folder
        .command()
        .current_dir(&folder.0)
        .args(["start", "rc.litzsim"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let started: Value = serde_json::from_slice(&output.stdout).unwrap();
    terminal(
        &folder,
        started["runDirectory"].as_str().unwrap(),
        "completed",
    );
    assert_eq!(fs::read(copy.join("notes.csv")).unwrap(), b"keep");
    assert_eq!(
        fs::read_to_string(copy.join("status.json")).unwrap(),
        status
    );
    assert!(copy.join("pinned").is_file());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("20261211-100001.deleting")
    );
}

#[test]
fn deleting_recovery_only_removes_the_marked_run_even_after_status_is_gone() {
    use std::fs;
    let folder = TestDirectory::new("deleting-recovery");
    let root = folder.0.join("runs/rc");
    fs::write(
        folder.0.join("rc.litzsim"),
        include_bytes!("../../../examples/rc.litzsim"),
    )
    .unwrap();
    let leftovers = [
        "notes",
        "20261211-100001",
        "20261211-100002",
        "20261211-100004",
    ];
    for id in leftovers {
        let dir = root.join(format!("{id}.deleting"));
        fs::create_dir_all(dir.join("run")).unwrap();
        fs::write(dir.join("run/sample"), "keep").unwrap();
    }
    let id = "20261211-100003";
    fs::write(root.join("20261211-100002.deleting/litzsim-delete"), id).unwrap();
    fs::write(
        root.join("20261211-100004.deleting/litzsim-delete"),
        "20261211-100004",
    )
    .unwrap();
    // The interrupted deletion has already removed status.json.
    let owned = root.join(format!("{id}.deleting"));
    fs::create_dir_all(owned.join("run")).unwrap();
    mark_interrupted_deletion(&owned, id);
    fs::write(owned.join("run/result.litzwave"), "partial").unwrap();

    let output = folder
        .command()
        .current_dir(&folder.0)
        .args(["start", "rc.litzsim"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let started: Value = serde_json::from_slice(&output.stdout).unwrap();
    terminal(
        &folder,
        started["runDirectory"].as_str().unwrap(),
        "completed",
    );
    assert!(!owned.try_exists().unwrap());
    let diagnostic = String::from_utf8(output.stderr).unwrap();
    for id in leftovers {
        let name = format!("{id}.deleting");
        assert_eq!(
            fs::read(root.join(&name).join("run/sample")).unwrap(),
            b"keep"
        );
        assert!(diagnostic.contains(&name), "{diagnostic}");
    }
}

#[test]
fn deleting_a_run_refuses_an_existing_destination_and_allows_a_clean_retry() {
    use std::fs;
    let folder = TestDirectory::new("deleting-collision");
    let id = "20261211-100001";
    let run = folder.0.join("runs/rc").join(id);
    let trash = run.with_extension("deleting");
    fs::create_dir_all(&run).unwrap();
    let status = json!({ "runId": id, "circuit":"rc.litzsim", "startedAt":0, "revision": "r", "state": "completed",
        "simulatedTime": 1, "stopTime": 1, "solverPid": null })
    .to_string();
    fs::write(run.join("status.json"), &status).unwrap();
    fs::File::create_new(run.join("status.lock")).unwrap();
    fs::create_dir(&trash).unwrap();
    fs::write(trash.join("sample"), "keep").unwrap();
    let delete = ["delete", run.to_str().unwrap()];
    assert_eq!(folder.run(&delete, false)["error"]["code"], "runInUse");
    assert_eq!(fs::read(trash.join("sample")).unwrap(), b"keep");
    assert_eq!(fs::read_to_string(run.join("status.json")).unwrap(), status);
    fs::remove_file(trash.join("sample")).unwrap();
    assert_eq!(folder.run(&delete, false)["error"]["code"], "runInUse");
    fs::remove_dir(&trash).unwrap();
    assert_eq!(folder.run(&delete, true)["runId"], id);
    assert!(!run.try_exists().unwrap() && !trash.try_exists().unwrap());
}

#[test]
fn admission_keeps_pinned_and_named_runs_and_the_ten_newest_others_of_each_circuit() {
    use std::fs;
    let folder = TestDirectory::new("retention");
    let rc = include_bytes!("../../../examples/rc.litzsim");
    fs::write(folder.0.join("a.litzsim"), rc).unwrap();
    fs::write(folder.0.join("b.litzsim"), rc).unwrap();
    let root = folder.0.join("runs/a");
    // An old run left marked running must not be removed by admission.
    let stale = "20000101-000000";
    let status = json!({ "runId": stale, "circuit": "a.litzsim", "startedAt": 0, "revision": "old",
        "state": "running", "simulatedTime": 0, "stopTime": 1, "solverPid": null });
    fs::create_dir_all(root.join(stale)).unwrap();
    fs::write(root.join(stale).join("status.json"), status.to_string()).unwrap();
    fs::File::create_new(root.join(stale).join("status.lock")).unwrap();
    let start = |file: &str| {
        let started = folder.run(&["start", file], true);
        let id = started["runId"].as_str().unwrap();
        assert!(is_run_name(id), "{id}");
        let path = started["runDirectory"].as_str().unwrap();
        assert_eq!(PathBuf::from(path).file_name().unwrap(), id);
        let status = terminal(&folder, path, "completed");
        assert_eq!(status["circuit"], file);
        assert!(status["startedAt"].as_f64().unwrap() > 1.7e12);
        let bytes: u64 = fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len())
            .sum();
        assert_eq!(status["sizeBytes"], bytes);
        started
    };
    let ids =
        |runs: &[Value]| -> Vec<Value> { runs.iter().map(|run| run["runId"].clone()).collect() };

    let other = start("b.litzsim");
    let pinned = start("a.litzsim");
    let pinned_dir = pinned["runDirectory"].as_str().unwrap();
    assert_eq!(folder.run(&["pin", pinned_dir], true)["pinned"], true);
    let named = start("a.litzsim");
    let named_dir = named["runDirectory"].as_str().unwrap();
    folder.run(&["name", named_dir, "기준"], true);
    let mut unpinned: Vec<Value> = Vec::new();
    for count in 1..=12 {
        let started = start("a.litzsim");
        let expected = match count {
            11 | 12 => vec![unpinned[count - 11]["runId"].clone()],
            _ => vec![],
        };
        assert_eq!(started["pruned"], json!(expected), "run {count}");
        unpinned.push(started);
    }
    assert!(root.join(stale).is_dir());
    for gone in &unpinned[..2] {
        assert!(!PathBuf::from(gone["runDirectory"].as_str().unwrap()).exists());
    }

    // The circuit's runs, newest first, not those of `b`.
    let listed = folder.run(&["runs", "a.litzsim"], true);
    let listed = listed["runs"].as_array().unwrap();
    let mut expected = ids(&unpinned[2..]);
    expected.reverse();
    expected.extend([
        named["runId"].clone(),
        pinned["runId"].clone(),
        json!(stale),
    ]);
    assert_eq!(ids(listed), expected);
    let latest_dir = unpinned.last().unwrap()["runDirectory"].as_str().unwrap();
    assert_eq!(
        listed[0]["sizeBytes"],
        folder.run(&["status", latest_dir], true)["sizeBytes"]
    );
    // The last run is the first one of the list without the runs of a set.
    let case = root.join("29990101-000000");
    fs::create_dir(&case).unwrap();
    let mut status: Value =
        serde_json::from_slice(&fs::read(PathBuf::from(latest_dir).join("status.json")).unwrap())
            .unwrap();
    status["runId"] = json!("29990101-000000");
    status["startedAt"] = json!(32_472_144_000_000_u64);
    fs::write(case.join("status.json"), status.to_string()).unwrap();
    fs::write(case.join("status.lock"), "").unwrap();
    // A core keeps when each run started, so every reading of an edited record asks a new one.
    let latest = |file: &str| -> Value {
        let (mut child, mut input, mut output) = folder.serve();
        let request = json!({ "op": "latestRun", "file": folder.0.join(file) });
        let mut lines = [String::new(), String::new()];
        for line in &mut lines {
            writeln!(input, "{request}").unwrap();
            output.read_line(line).unwrap();
        }
        drop(input);
        child.wait().unwrap();
        assert_eq!(lines[0], lines[1]);
        serde_json::from_str::<Value>(&lines[0]).unwrap()["run"].clone()
    };
    // A batch of one condition is a run like another. The list and the last run agree.
    for (record, grouped) in [
        (json!({ "caseCount": 1 }), false),
        (json!({ "caseCount": 2 }), true),
        (json!({ "caseCount": 1, "injection": {} }), true),
        (json!({ "caseCount": 1, "stimulus": {} }), true),
        (json!({ "caseId": "from an earlier version" }), true),
        (json!([]), true),
    ] {
        fs::write(case.join("case.json"), record.to_string()).unwrap();
        let newest = &folder.run(&["runs", "a.litzsim"], true)["runs"][0];
        assert_eq!(newest.get("grouped").is_some(), grouped, "{record}");
        let last = latest("a.litzsim");
        assert_eq!(last["runId"] == listed[0]["runId"], grouped, "{record}");
    }
    // Its name has a later local time, but it started before the others: the clock was set back.
    fs::write(case.join("case.json"), r#"{"caseCount":1}"#).unwrap();
    status["startedAt"] = json!(1000);
    fs::write(case.join("status.json"), status.to_string()).unwrap();
    let last = latest("a.litzsim");
    assert_eq!(last["runId"], listed[0]["runId"]);
    assert_eq!(last["state"], "completed");
    assert!(last["endedAt"].as_f64().unwrap() >= last["startedAt"].as_f64().unwrap());
    fs::copy(folder.0.join("a.litzsim"), folder.0.join("unused.litzsim")).unwrap();
    assert_eq!(latest("unused.litzsim"), Value::Null);
    fs::remove_dir_all(&case).unwrap();
    // Naming a run does not pin it.
    assert_eq!(listed[10]["name"], "기준");
    assert_eq!(listed[10]["pinned"], false);
    assert_eq!(listed[11]["pinned"], true);
    assert_eq!(listed[12]["circuit"], "a.litzsim");
    // Listing settled the stale run as failed; it is now an old, finished run.
    assert_eq!(listed[12]["state"], "failed");
    let all = folder.run(&["runs", "."], true);
    assert_eq!(all["runs"].as_array().unwrap().len(), 14);
    assert!(
        all["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["circuit"] == "b.litzsim" && r["runId"] == other["runId"])
    );

    // A run whose files another program holds open stays; admission goes on.
    let oldest = unpinned[2]["runDirectory"].as_str().unwrap().to_owned();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(PathBuf::from(&oldest).join("result.litzwave"))
            .unwrap();
        let next = start("a.litzsim");
        assert_eq!(next["pruned"], json!([stale]));
        assert!(PathBuf::from(&oldest).join("status.json").is_file());
        assert!(
            folder.run(&["status", &oldest], true)["sizeBytes"]
                .as_u64()
                .unwrap()
                > 0
        );
        let refused = folder.run(&["delete", &oldest], false);
        assert_eq!(refused["error"]["code"], "runInUse");
        assert!(PathBuf::from(&oldest).join("result.litzwave").is_file());
        drop(held);
        let after = start("a.litzsim");
        assert_eq!(
            after["pruned"],
            json!([unpinned[2]["runId"], unpinned[3]["runId"]])
        );
    }
    #[cfg(not(windows))]
    {
        let next = start("a.litzsim");
        assert_eq!(next["pruned"], json!([stale, unpinned[2]["runId"]]));
    }
    assert!(!PathBuf::from(&oldest).exists());
    let listed = folder.run(&["runs", "a.litzsim"], true);
    let listed = listed["runs"].as_array().unwrap();
    let kept = listed.iter().filter(|run| {
        run["circuit"] == "a.litzsim" && run["pinned"] == false && run.get("name").is_none()
    });
    assert_eq!(kept.count(), 10);

    // A run that loses its name goes at the next admission, unless it is pinned.
    folder.run(&["name", pinned_dir, "고정과 이름"], true);
    folder.run(&["name", pinned_dir, ""], true);
    folder.run(&["name", named_dir, ""], true);
    let next = start("a.litzsim");
    let pruned = next["pruned"].as_array().unwrap();
    assert!(pruned.contains(&named["runId"]), "{pruned:?}");
    assert!(!PathBuf::from(named_dir).exists() && PathBuf::from(pinned_dir).is_dir());

    // Unpinning and deleting by hand; deleted runs leave no folder behind.
    assert_eq!(folder.run(&["unpin", pinned_dir], true)["pinned"], false);
    assert_eq!(folder.run(&["unpin", pinned_dir], true)["pinned"], false);
    folder.run(&["pin", pinned_dir], true);
    folder.run(&["delete", pinned_dir], true);
    let missing = folder.run(&["delete", pinned_dir], false);
    assert_eq!(missing["error"]["code"], "ioError");
    assert!(root.join("run-sequence.json").is_file());
    let left: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.ends_with(".lock") && name != "run-sequence.json")
        .collect();
    assert_eq!(left.len(), 10, "{left:?}");
    assert!(Path::new(other["runDirectory"].as_str().unwrap()).is_dir());
    assert!(left.iter().all(|name| is_run_name(name)), "{left:?}");

    // A case-only rename shares the limit only where the two spellings
    // address the same folder. All ten remaining runs use the old spelling.
    let shared = folder.0.join("runs/A").is_dir();
    fs::rename(folder.0.join("a.litzsim"), folder.0.join("A.litzsim")).unwrap();
    let next = start("A.litzsim");
    let listed = folder.run(&["runs", "A.litzsim"], true);
    if shared {
        assert_eq!(next["pruned"].as_array().unwrap().len(), 1);
        assert_eq!(listed["runs"].as_array().unwrap().len(), 10);
        assert_eq!(listed["runs"][1]["circuit"], "a.litzsim");
    } else {
        assert_eq!(next["pruned"], json!([]));
        assert_eq!(listed["runs"].as_array().unwrap().len(), 1);
        assert!(left.iter().all(|id| root.join(id).is_dir()));
    }
    let path = next["runDirectory"].as_str().unwrap();
    folder.run(&["pin", path], true);
    folder.run(&["name", path, "기준"], true);
    folder.run(&["delete", path], true);

    // Two distinct files can also differ only in the extension's case.
    if !folder.0.join("A.LITZSIM").exists() {
        fs::write(folder.0.join("A.LITZSIM"), rc).unwrap();
        start("A.litzsim");
        assert_eq!(folder.run(&["runs", "A.LITZSIM"], true)["runs"], json!([]));
        assert_eq!(
            folder.run(&["runs", "A.LITZSIM", "--current"], true)["runs"],
            json!({})
        );
    }
}

/// Everything under a folder except lock files, with the bytes of each file.
fn stored_files(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    use sha2::{Digest, Sha256};
    fn walk(root: &Path, at: &Path, found: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(root).unwrap().display().to_string();
            if path.is_dir() {
                found.insert(format!("{name}/"), Vec::new());
                walk(root, &path, found);
            } else if !name.ends_with(".lock") {
                found.insert(name, Sha256::digest(std::fs::read(&path).unwrap()).to_vec());
            }
        }
    }
    let mut found = std::collections::BTreeMap::new();
    walk(root, root, &mut found);
    found
}

fn without_runs(
    files: &std::collections::BTreeMap<String, Vec<u8>>,
    runs: &[&Path],
) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut files = files.clone();
    files.retain(|name, _| !runs.iter().any(|run| Path::new(name).starts_with(run)));
    files
}

fn completed_run(folder: &TestDirectory, file: &str) -> String {
    let started = folder.run(&["start", file], true);
    terminal(
        folder,
        started["runDirectory"].as_str().unwrap(),
        "completed",
    );
    started["runId"].as_str().unwrap().to_owned()
}

#[test]
fn end_state_never_publishes_a_preexisting_pending_file() {
    use std::fs;
    let folder = TestDirectory::new("end-state-pending");
    let src = include_bytes!("../../../examples/rc.litzsim");
    fs::write(folder.0.join("rc.litzsim"), src).unwrap();
    fs::write(folder.0.join("reference.litzsim"), src).unwrap();
    let id = completed_run(&folder, "reference.litzsim");
    let reference = folder.0.join("runs/reference").join(id);
    let mut saved: Value =
        serde_json::from_slice(&fs::read(reference.join("end-state.json")).unwrap()).unwrap();
    assert_ne!(saved["boundary"]["storage"][0]["value"], 2.25);
    saved["boundary"]["storage"][0]["value"] = json!(2.25);

    let (run, gate, mut supervisor) = reserved_supervisor(&folder, false);
    fs::write(
        run.join("end-state.pending"),
        json!({"revision":saved["revision"],"boundary":saved["boundary"]}).to_string(),
    )
    .unwrap();
    drop(gate);
    assert!(supervisor.wait().unwrap().success());
    let path = run.to_str().unwrap();
    let status = folder.run(&["status", path], true);
    assert_eq!(status["state"], "completed");
    assert_eq!(status["revision"], saved["revision"]);
    assert_eq!(status["simulationRevision"], saved["simulationRevision"]);
    assert_eq!(status["build"], saved["build"]);
    assert_eq!(status["writtenTime"], saved["boundary"]["time_s"]);
    assert_eq!(
        fs::read(run.join("result.litzwave")).unwrap(),
        fs::read(reference.join("result.litzwave")).unwrap()
    );
    assert!(!run.join("end-state.json").exists());
    assert!(!run.join("end-state.pending").exists());
    let result = folder.run(&["apply-end-state", "rc.litzsim", path], false);
    assert_eq!(result["error"]["reason"], "rerunRequired");
    assert_eq!(fs::read(folder.0.join("rc.litzsim")).unwrap(), src);
}

#[test]
fn end_state_keeps_an_unrecorded_pair_and_undo_restores_the_actual_working_file() {
    use std::fs;
    let dir = TestDirectory::new("end-state");
    let file = "buck.litzsim";
    let path = dir.0.join(file);
    let mut doc: Value =
        serde_json::from_slice(include_bytes!("../../../examples/buck.litzsim")).unwrap();
    doc["parts"]["L1"].as_object_mut().unwrap().remove("record");
    doc["simulation"]["outputStart_s"] = json!(0.001);
    fs::write(&path, doc.to_string()).unwrap();
    let id = completed_run(&dir, file);
    let run = format!("runs/buck/{id}");
    let preview = || dir.run(&["apply-end-state", file, &run], true);
    let apply = |revision, ok| {
        dir.run(
            &[
                "apply-end-state",
                file,
                &run,
                "--expect",
                revision,
                "--undo-dir",
                "backup",
            ],
            ok,
        )
    };
    let before = preview();
    assert_eq!(before["source"]["runId"], id);
    assert_eq!(before["applied"], false);
    doc["parts"]["C1"]["showName"] = json!(false);
    let original = format!("{}\r\n", doc);
    fs::write(&path, &original).unwrap();
    assert_eq!(
        apply(before["revision"].as_str().unwrap(), false)["error"]["code"],
        "revisionConflict"
    );
    assert!(!dir.0.join("backup").exists());
    let current = preview();
    assert_eq!(current["changes"], before["changes"]);
    assert_eq!(current["changes"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes());
    let applied = apply(current["revision"].as_str().unwrap(), true);
    let receipt = &applied["receipt"];
    assert_eq!(applied["changes"], current["changes"]);
    assert_eq!(
        fs::read(dir.0.join("backup/previous.litzsim")).unwrap(),
        original.as_bytes()
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(dir.0.join("backup/receipt.json")).unwrap())
            .unwrap(),
        *receipt
    );
    let reopened = dir.run(&["inspect", file, "--json"], true);
    assert_eq!(reopened["revision"], receipt["afterRevision"]);
    assert_eq!(reopened["document"]["parts"]["C1"]["showName"], false);
    for change in applied["changes"].as_array().unwrap() {
        let part = change["id"].as_str().unwrap();
        let key = change["key"].as_str().unwrap();
        assert_eq!(
            reopened["document"]["parts"][part]["parameters"][key],
            change["to"]
        );
    }
    let edited = fs::read(&path).unwrap();
    assert_eq!(
        apply(reopened["revision"].as_str().unwrap(), false)["error"]["code"],
        "simulationRevisionConflict"
    );
    assert_eq!(fs::read(&path).unwrap(), edited);
    dir.run(
        &[
            "undo",
            file,
            "--expect",
            receipt["afterRevision"].as_str().unwrap(),
            "--before",
            receipt["beforeRevision"].as_str().unwrap(),
            "--previous",
            "backup/previous.litzsim",
        ],
        true,
    );
    assert_eq!(fs::read(path).unwrap(), original.as_bytes());
}

#[test]
fn end_state_keeps_undo_outside_runs_even_through_directory_aliases() {
    use std::fs;
    let folder = TestDirectory::new("end-state-undo");
    let src = include_bytes!("../../../examples/rc.litzsim");
    let file = folder.0.join("rc.litzsim");
    fs::write(&file, src).unwrap();
    fs::write(folder.0.join("other.litzsim"), src).unwrap();
    let run = format!("runs/rc/{}", completed_run(&folder, "rc.litzsim"));
    let other = folder
        .0
        .join("runs/other")
        .join(completed_run(&folder, "other.litzsim"));
    let nested = folder.0.join(&run).join("nested");
    fs::create_dir(&nested).unwrap();
    let mut working: Value = serde_json::from_slice(src).unwrap();
    working["parts"]["C1"]["showName"] = json!(false);
    let original = working.to_string();
    fs::write(&file, &original).unwrap();
    let preview = folder.run(&["apply-end-state", "rc.litzsim", &run], true);
    let reject = |undo: &Path| {
        let reply = folder.run(
            &[
                "apply-end-state",
                "rc.litzsim",
                &run,
                "--expect",
                preview["revision"].as_str().unwrap(),
                "--undo-dir",
                undo.to_str().unwrap(),
            ],
            false,
        );
        assert_eq!(reply["error"]["reason"], "undoInRun", "{undo:?}");
        assert_eq!(reply["error"]["targetId"], "--undo-dir");
        assert!(!folder.0.join(undo).exists());
        assert_eq!(fs::read(&file).unwrap(), original.as_bytes());
    };
    reject(&Path::new(&run).join("undo"));
    reject(&nested.join("undo"));
    reject(&nested.join("../undo"));
    #[cfg(windows)]
    reject(&Path::new(&run.to_uppercase()).join("undo"));
    let alias = folder.0.join("alias");
    link_folder(&other, &alias);
    reject(Path::new("alias/undo"));
    unlink_folder(&alias);
}

#[test]
fn end_state_requires_the_completed_runs_own_values_and_snapshot() {
    use std::fs;
    let dir = TestDirectory::new("end-state-source");
    let file = "rc.litzsim";
    let src = include_bytes!("../../../examples/rc.litzsim");
    fs::write(dir.0.join(file), src).unwrap();
    let run = |id: String| dir.0.join("runs/rc").join(id);
    let first = run(completed_run(&dir, file));
    let second = run(completed_run(&dir, file));
    let side = first.join("end-state.json");
    let bytes = fs::read(&side).unwrap();
    let revision = dir.run(&["inspect", file, "--json"], true);
    let reject = |reason: &str| {
        let result = dir.run(
            &[
                "apply-end-state",
                file,
                first.to_str().unwrap(),
                "--expect",
                revision["revision"].as_str().unwrap(),
                "--undo-dir",
                "undo",
            ],
            false,
        );
        assert_eq!(result["error"]["reason"], reason);
        assert!(!dir.0.join("undo").exists());
        assert_eq!(fs::read(dir.0.join(file)).unwrap(), src);
    };
    fs::copy(second.join("end-state.json"), &side).unwrap();
    reject("damaged");
    let mut damaged: Value = serde_json::from_slice(&bytes).unwrap();
    damaged["boundary"]["storage"][0]["value"] = json!(1234);
    fs::write(&side, damaged.to_string()).unwrap();
    reject("damaged");
    fs::remove_file(&side).unwrap();
    reject("rerunRequired");
    assert_eq!(
        dir.run(&["status", first.to_str().unwrap()], true)["state"],
        "completed"
    );
    fs::write(&side, bytes).unwrap();
    fs::write(
        first.join("circuit.litzsim"),
        include_bytes!("../../../examples/rlc.litzsim"),
    )
    .unwrap();
    reject("snapshotMismatch");
}

fn write_run(root: &Path, id: &str, circuit: &str, state: &str, started: f64) {
    let run = root.join(id);
    std::fs::create_dir_all(&run).unwrap();
    let status = json!({ "runId": id, "circuit": circuit, "startedAt": started, "revision": "r",
        "state": state, "simulatedTime": 0, "stopTime": 1, "solverPid": null });
    std::fs::write(run.join("status.json"), status.to_string()).unwrap();
    std::fs::File::create_new(run.join("status.lock")).unwrap();
}

fn link_folder(target: &Path, link: &Path) {
    #[cfg(windows)]
    assert!(
        Command::new("cmd")
            .args(["/D", "/C", "mklink", "/J"])
            // `mklink` reads a slash as the start of an option.
            .args([link, target].map(|path| path.to_str().unwrap().replace('/', "\\")))
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

fn unlink_folder(link: &Path) {
    #[cfg(windows)]
    std::fs::remove_dir(link).unwrap();
    #[cfg(unix)]
    std::fs::remove_file(link).unwrap();
}

#[test]
fn clear_removes_exactly_the_listed_runs_and_nothing_else() {
    use std::fs;
    let folder = TestDirectory::new("clear");
    let rc = include_bytes!("../../../examples/rc.litzsim");
    for name in ["a", "b", "gone"] {
        fs::write(folder.0.join(format!("{name}.litzsim")), rc).unwrap();
    }
    let runs = folder.0.join("runs");
    let run = |circuit: &str, id: &str| Path::new("runs").join(circuit).join(id);
    let full = |path: &Path| folder.0.join(path).to_str().unwrap().to_owned();

    let old: Vec<_> = (0..2)
        .map(|_| completed_run(&folder, "a.litzsim"))
        .collect();
    let pinned = completed_run(&folder, "a.litzsim");
    folder.run(&["pin", &full(&run("a", &pinned))], true);
    let named = completed_run(&folder, "a.litzsim");
    folder.run(&["name", &full(&run("a", &named)), "기준"], true);
    let shown = completed_run(&folder, "a.litzsim");
    // The last run started failed before it had a waveform.
    let failed = "20991231-235959";
    write_run(&runs.join("a"), failed, "a.litzsim", "failed", 4.0e12);
    // A sweep table, and a run of the layout before circuits had folders.
    fs::create_dir(runs.join("a/sweeps")).unwrap();
    fs::write(runs.join("a/sweeps/20260101-000000.json"), "{}").unwrap();
    write_run(&runs, "20260101-000000", "a.litzsim", "completed", 1.0);
    let other = completed_run(&folder, "b.litzsim");
    let orphan = completed_run(&folder, "gone.litzsim");
    fs::remove_file(folder.0.join("gone.litzsim")).unwrap();

    let before = stored_files(&folder.0);
    let listed = folder.run(&["clear", "."], true);
    assert_eq!(stored_files(&folder.0), before);
    let circuits = listed["circuits"].as_array().unwrap();
    let find = |name: &str| circuits.iter().find(|c| c["circuit"] == name).unwrap();
    assert_eq!(circuits.len(), 3, "{listed}");
    assert_eq!(listed["problems"], json!([]));
    let a = find("a.litzsim");
    assert_eq!((&a["runs"], &a["keptRuns"]), (&json!(6), &json!(2)));
    assert_eq!(a["lastRuns"], json!([failed, shown]));
    assert_eq!(a["remove"], json!([old[1], old[0]]));
    let size: u64 = before
        .keys()
        .filter(|name| Path::new(name).starts_with("runs/a") && !name.ends_with('/'))
        .filter(|name| !name.contains("sweeps") && !name.ends_with("run-sequence.json"))
        .map(|name| fs::metadata(folder.0.join(name)).unwrap().len())
        .sum();
    assert_eq!(a["sizeBytes"], size);
    assert_eq!(find("b.litzsim")["remove"], json!([]));
    let gone = find("gone.litzsim");
    assert_eq!(gone["fileState"], "missing");
    assert_eq!(gone["remove"], json!([orphan]));
    assert_eq!(listed["removeRuns"], 3);

    // A run that finished after the list makes it a different removal.
    let revision = listed["revision"].as_str().unwrap();
    let newer = completed_run(&folder, "a.litzsim");
    // Its waveform is older than the failed run, so `shown` can go now.
    let before = stored_files(&folder.0);
    let refused = folder.run(&["clear", ".", "--expect", revision], false);
    assert_eq!(refused["error"]["code"], "runsChanged");
    assert_eq!(stored_files(&folder.0), before);

    let listed = folder.run(&["clear", "."], true);
    let revision = listed["revision"].as_str().unwrap();
    let cleared = folder.run(&["clear", ".", "--expect", revision], true);
    assert_eq!(cleared["removedRuns"], 4);
    assert_eq!(cleared["sizeBytes"], listed["removeBytes"]);
    let mut gone = vec![run("gone", &orphan), run("a", &shown)];
    gone.extend(old.iter().map(|id| run("a", id)));
    let gone: Vec<_> = gone.iter().map(PathBuf::as_path).collect();
    let after = stored_files(&folder.0);
    assert_eq!(after, without_runs(&before, &gone));

    // Giving up the last runs too still leaves what the user marked.
    let listed = folder.run(&["clear", "a.litzsim", "--include-last"], true);
    assert_eq!(listed["circuits"][0]["remove"], json!([failed, newer]));
    let revision = listed["revision"].as_str().unwrap();
    let wrong_scope = folder.run(&["clear", "a.litzsim", "--expect", revision], false);
    assert_eq!(wrong_scope["error"]["code"], "runsChanged");
    folder.run(
        &["clear", "a.litzsim", "--include-last", "--expect", revision],
        true,
    );
    let gone = [run("a", failed), run("a", &newer)];
    let gone: Vec<_> = gone.iter().map(PathBuf::as_path).collect();
    assert_eq!(stored_files(&folder.0), without_runs(&after, &gone));
    assert!(runs.join("b").join(other).is_dir());

    let missing = folder.run(&["clear", "typo.litzsim"], false);
    assert_eq!(missing["error"]["code"], "ioError");
}

#[test]
fn clearing_confirmed_runs_checks_each_one_again() {
    use std::fs;
    let folder = TestDirectory::new("clear-confirmed");
    let rc = include_bytes!("../../../examples/rc.litzsim");
    fs::write(folder.0.join("a.litzsim"), rc).unwrap();
    write_long_rc(&folder);
    let (mut child, mut input, mut output) = folder.serve();
    let mut ask = |request: Value| -> Value {
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let root = folder.0.join("runs/a");
    let file = folder.0.join("a.litzsim");
    let ids: Vec<_> = (0..5)
        .map(|_| completed_run(&folder, "a.litzsim"))
        .collect();
    let listed = ask(json!({"op": "runStorage", "file": file}));
    let removable = listed["circuits"][0]["removable"].as_array().unwrap();
    assert_eq!(removable.len(), 5);
    let shown = deletion_identity::read(&root.join(&ids[4])).unwrap();
    assert_eq!(removable[0]["identity"], shown);
    let confirmed: Vec<_> = removable
        .iter()
        .map(|run| json!({"runId": run["runId"], "identity": run["identity"]}))
        .collect();

    // After the user confirmed: one run is pinned, another is replaced by a
    // folder of the same name, a third is open elsewhere, and a new one ends.
    folder.run(&["pin", root.join(&ids[0]).to_str().unwrap()], true);
    let aside = folder.0.join("aside");
    fs::rename(root.join(&ids[1]), &aside).unwrap();
    fs::create_dir(root.join(&ids[1])).unwrap();
    for entry in fs::read_dir(&aside).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), root.join(&ids[1]).join(entry.file_name())).unwrap();
    }
    #[cfg(windows)]
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(root.join(&ids[2]).join("result.litzwave"))
            .unwrap()
    };
    let newer = completed_run(&folder, "a.litzsim");
    let before = stored_files_except(&folder.0, cfg!(windows).then_some(ids[2].as_str()));
    let cleared =
        ask(json!({"op": "clearRuns", "file": file, "confirmed": confirmed, "keepLast": true}));
    #[cfg(windows)]
    {
        assert_eq!(cleared["removed"], json!([ids[3], ids[4]]), "{cleared}");
        let left = cleared["left"].as_array().unwrap();
        let reasons: Vec<_> = left
            .iter()
            .map(|run| (&run["runId"], &run["reason"]))
            .collect();
        assert_eq!(
            reasons,
            [
                (&json!(ids[0]), &json!("kept")),
                (&json!(ids[1]), &json!("changed")),
                (&json!(ids[2]), &json!("inUse")),
            ]
        );
        assert_eq!(left[2]["error"]["code"], "runInUse");
        let gone = [&ids[3], &ids[4]].map(|id| Path::new("runs/a").join(id));
        let gone: Vec<_> = gone.iter().map(PathBuf::as_path).collect();
        assert_eq!(
            stored_files_except(&folder.0, Some(&ids[2])),
            without_runs(&before, &gone)
        );
        assert!(root.join(&ids[2]).join("status.json").is_file());
        drop(held);
        let retried = ask(json!({
            "op": "clearRuns", "file": file, "confirmed": [confirmed[2]], "keepLast": true
        }));
        assert_eq!(retried["removed"], json!([ids[2]]));
    }
    #[cfg(not(windows))]
    {
        drop(before);
        assert_eq!(cleared["removed"], json!([ids[2], ids[3], ids[4]]));
    }
    assert!(root.join(&newer).is_dir());

    // A batch measures its run after it completed and still holds the circuit.
    let extra = completed_run(&folder, "a.litzsim");
    fs::write(root.join(&newer).join("case.json"), "{}").unwrap();
    let batch = fs::File::options()
        .write(true)
        .open(root.join("a.litzsim.active.lock"))
        .unwrap();
    batch.lock().unwrap();
    let admission = std::fs::File::open(root.join("admission.lock")).unwrap();
    admission.lock().unwrap();
    let busy = ask(json!({"op": "runStorage", "file": file}));
    assert_eq!(busy["circuits"][0]["batchRuns"], 1, "{busy}");
    drop(admission);
    let listed = ask(json!({"op": "runStorage", "file": file}));
    let shown = listed["circuits"][0]["removable"].as_array().unwrap();
    assert!(shown.iter().all(|run| run["runId"] != newer), "{listed}");
    let identity = deletion_identity::read(&root.join(&newer)).unwrap();
    let request = json!({"op": "clearRuns", "file": file, "keepLast": false,
        "confirmed": [{"runId": newer, "identity": identity}]});
    assert_eq!(ask(request.clone())["left"][0]["reason"], "batch");
    drop(batch);
    assert_eq!(ask(request)["removed"], json!([newer]));
    assert!(root.join(extra).is_dir());

    // A running run stays, and so does the last one while it is to be kept.
    let started = folder.run(&["start", "long.litzsim"], true);
    let directory = started["runDirectory"].as_str().unwrap();
    let long = folder.0.join("long.litzsim");
    let listed = ask(json!({"op": "runStorage", "file": long}));
    assert_eq!(listed["circuits"][0]["activeRuns"], 1);
    assert_eq!(listed["circuits"][0]["removable"], json!([]));
    let forced = json!([{"runId": started["runId"], "identity": "1-1"}]);
    let request = json!({"op": "clearRuns", "file": long, "confirmed": forced, "keepLast": false});
    assert_eq!(ask(request)["left"][0]["reason"], "running");
    folder.run(&["stop", directory], true);
    terminal(&folder, directory, "canceled");
    let listed = ask(json!({"op": "runStorage", "file": long}));
    let last = &listed["circuits"][0]["removable"][0];
    let forced = json!([{"runId": last["runId"], "identity": last["identity"]}]);
    let request = |keep: bool| json!({"op": "clearRuns", "file": long, "confirmed": forced, "keepLast": keep});
    assert_eq!(ask(request(true))["left"][0]["reason"], "last");
    assert_eq!(ask(request(false))["removed"], json!([started["runId"]]));
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn automatic_cleanup_keeps_nested_runs_outside_the_ten_newest() {
    let folder = TestDirectory::new("retention-nested");
    std::fs::write(
        folder.0.join("a.litzsim"),
        include_bytes!("../../../examples/rc.litzsim"),
    )
    .unwrap();
    let root = folder.0.join("runs/a");
    let start = || root.join(completed_run(&folder, "a.litzsim"));
    let older = start();
    let outer = start();
    let snapshot = outer.join("circuit.litzsim");
    let inner = completed_run(&folder, snapshot.to_str().unwrap());
    let path = outer.join("runs/circuit").join(inner);
    folder.run(&["pin", path.to_str().unwrap()], true);
    let before = stored_files(&outer);
    // Counting the protected run would evict an older ordinary run one slot early.
    let mut newer: Vec<_> = (0..9).map(|_| start()).collect();
    assert!(older.is_dir(), "the protected run took a retention slot");
    newer.extend([start(), start()]);
    assert!(!older.exists());
    assert!(outer.is_dir(), "pruned the parent of a pinned run");
    assert_eq!(stored_files(&outer), before);
    assert!(!newer[0].exists());
    assert!(newer[1..].iter().all(|path| path.is_dir()));
}

#[test]
fn clearing_keeps_a_run_whose_folder_holds_runs_of_its_own() {
    use std::fs;
    let folder = TestDirectory::new("clear-nested");
    fs::write(
        folder.0.join("a.litzsim"),
        include_bytes!("../../../examples/rc.litzsim"),
    )
    .unwrap();
    let root = folder.0.join("runs/a");
    let ids: Vec<_> = (0..4)
        .map(|_| completed_run(&folder, "a.litzsim"))
        .collect();
    let listed = folder.run(&["clear", "a.litzsim"], true);
    let revision = listed["revision"].as_str().unwrap();
    assert_eq!(listed["removeRuns"], 3);
    let confirmed: Vec<_> = ids[..3]
        .iter()
        .map(
            |id| json!({"runId": id, "identity": deletion_identity::read(&root.join(id)).unwrap()}),
        )
        .collect();

    // After the user confirmed, the snapshot of a run is run again and kept.
    let snapshot = format!("runs/a/{}/circuit.litzsim", ids[0]);
    let inner = folder.run(&["start", &snapshot], true);
    let inner = inner["runDirectory"].as_str().unwrap();
    terminal(&folder, inner, "completed");
    folder.run(&["pin", inner], true);
    folder.run(&["name", inner, "baseline"], true);
    // `runs` may also be a link, or something that is no folder at all.
    let elsewhere = folder.0.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let link = root.join(&ids[1]).join("runs");
    link_folder(&elsewhere, &link);
    fs::remove_dir(&elsewhere).unwrap();
    fs::write(root.join(&ids[2]).join("runs"), "").unwrap();

    let before = stored_files_except(&folder.0, Some(&ids[1]));
    let changed = folder.run(&["clear", "a.litzsim", "--expect", revision], false);
    assert_eq!(changed["error"]["code"], "runsChanged", "{changed}");
    let (mut child, mut input, mut output) = folder.serve();
    let request = json!({"op": "clearRuns", "file": folder.0.join("a.litzsim"),
        "confirmed": confirmed, "keepLast": true});
    writeln!(input, "{request}").unwrap();
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let cleared: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(cleared["removed"], json!([]), "{cleared}");
    let left = cleared["left"].as_array().unwrap();
    assert!(left.len() == 3 && left.iter().all(|run| run["reason"] == "nested"));
    drop(input);
    assert!(child.wait().unwrap().success());

    let listed = folder.run(&["clear", "a.litzsim"], true);
    assert_eq!(listed["removeRuns"], 0);
    assert_eq!(listed["circuits"][0]["nestedRuns"], 3);
    let problems = listed["problems"].as_array().unwrap();
    assert!(
        problems
            .iter()
            .all(|p| p["error"]["code"] == "runHoldsRuns")
    );
    assert_eq!(problems.len(), 3);
    for id in &ids[..3] {
        let reply = folder.run(&["delete", root.join(id).to_str().unwrap()], false);
        assert_eq!(reply["error"]["code"], "runHoldsRuns", "{reply}");
    }
    assert_eq!(stored_files_except(&folder.0, Some(&ids[1])), before);
    assert!(root.join(&ids[1]).join("status.json").is_file());
    unlink_folder(&link);

    // Deleting the last nested run leaves locks and the sequence behind.
    folder.run(&["delete", inner], true);
    let outer = root.join(&ids[0]);
    let nested = outer.join("runs");
    assert!(nested.join("circuit/run-sequence.json").is_file());
    let reply = folder.run(&["delete", outer.to_str().unwrap()], false);
    assert_eq!(reply["error"]["code"], "runHoldsRuns");
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("안쪽 runs 폴더")
    );
    fs::remove_dir_all(nested).unwrap();
    folder.run(&["delete", outer.to_str().unwrap()], true);
    assert!(!outer.exists());
}

#[cfg(windows)]
#[test]
fn a_running_batch_keeps_its_rows_beside_a_run_that_lost_its_supervisor() {
    use std::time::{Duration, Instant};
    let folder = TestDirectory::new("clear-batch");
    let write = |stop: f64, step: f64| {
        let mut document: Value =
            serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
        document["simulation"]["stopTime_s"] = json!(stop);
        document["simulation"]["outputStep_s"] = json!(step);
        std::fs::write(folder.0.join("rc.litzsim"), document.to_string()).unwrap();
    };
    write(100_000.0, 1.0);
    let cases = [500, 1000, 1500].map(|r| json!({"caseId": r.to_string(), "values": {"r": r}}));
    std::fs::write(
        folder.0.join("cases.json"),
        json!({"version": 1,
            "targets": {"r": {"op": "setParameter", "id": "R1", "key": "resistance_ohm"}},
            "cases": cases,
            "measures": [{"id": "v", "channel": "VC_V", "stat": "average", "from_s": 4.0, "to_s": 5.0}]})
        .to_string(),
    )
    .unwrap();
    let deadline = Instant::now() + SOLVER_WAIT_TIMEOUT;
    let started = folder.run(&["start", "rc.litzsim"], true);
    let lost = PathBuf::from(started["runDirectory"].as_str().unwrap());
    // Read the file, not the status: a listing would settle the record.
    let solver = loop {
        let status: Option<Value> = std::fs::read(lost.join("status.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        if let Some(pid) = status.as_ref().and_then(|s| s["solverPid"].as_u64()) {
            break pid;
        }
        assert!(Instant::now() < deadline, "{status:?}");
        std::thread::sleep(Duration::from_millis(2));
    };
    kill_supervisor(solver);
    write(5.0, 1e-5);

    let mut batch = folder
        .command()
        .args([
            "batch",
            "rc.litzsim",
            "--cases",
            "cases.json",
            "--jobs",
            "1",
        ])
        .current_dir(&folder.0)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let rows = || {
        let entries = std::fs::read_dir(folder.0.join("runs/rc")).unwrap();
        let paths = entries.map(|entry| entry.unwrap().path());
        paths
            .filter(|path| path.join("case.json").is_file())
            .count()
    };
    while rows() < 2 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    let listed = folder.run(&["clear", "rc.litzsim", "--include-last"], true);
    assert!(batch.try_wait().unwrap().is_none(), "the batch ended early");
    let status: Value =
        serde_json::from_slice(&std::fs::read(lost.join("status.json")).unwrap()).unwrap();
    assert_eq!(status["state"], "running");
    assert_eq!(listed["removeRuns"], 0, "{listed}");
    assert_eq!(listed["circuits"][0]["batchRuns"], 1);
    let output = batch.wait_with_output().unwrap();
    let table: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = table["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row["runDirectory"].is_string()));
    let listed = folder.run(&["clear", "rc.litzsim", "--include-last"], true);
    assert_eq!(listed["removeRuns"], 4, "{listed}");
}

fn stored_files_except(
    root: &Path,
    run: Option<&str>,
) -> std::collections::BTreeMap<String, Vec<u8>> {
    // Another program holds this run's waveform, so its bytes cannot be read.
    let hidden = run.map(|id| root.join("runs/a").join(id));
    let mut found = std::collections::BTreeMap::new();
    for entry in std::fs::read_dir(root.join("runs/a")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() && Some(&path) != hidden.as_ref() {
            let id = path.file_name().unwrap().to_str().unwrap().to_owned();
            for (name, bytes) in stored_files(&path) {
                found.insert(format!("runs/a/{id}/{name}"), bytes);
            }
        }
    }
    found
}

#[test]
fn clear_follows_a_linked_runs_folder_but_no_other_link() {
    use std::fs;
    let folder = TestDirectory::new("clear-links");
    let rc = include_bytes!("../../../examples/rc.litzsim");
    let (first, second) = (folder.0.join("first"), folder.0.join("second"));
    let (disk, spare) = (folder.0.join("disk"), folder.0.join("spare"));
    for path in [&first, &second, &disk, &spare] {
        fs::create_dir(path).unwrap();
    }
    // Two circuit folders keep their results on the same disk.
    fs::write(first.join("a.litzsim"), rc).unwrap();
    fs::write(second.join("b.litzsim"), rc).unwrap();
    link_folder(&disk, &first.join("runs"));
    link_folder(&disk, &second.join("runs"));
    let a = [0, 1].map(|_| completed_run(&folder, "first/a.litzsim"));
    let b = completed_run(&folder, "second/b.litzsim");
    let (mut child, mut input, mut output) = folder.serve();
    let mut ask = |request: Value| -> Value {
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };

    // `b` is not beside `first`, which does not make its file gone. Both folders
    // report the same folder for it, so the caller can count it once.
    let from = |listed: &Value, name: &str| -> Value {
        let circuits = listed["circuits"].as_array().unwrap();
        circuits
            .iter()
            .find(|c| c["circuit"] == name)
            .unwrap()
            .clone()
    };
    let here = ask(json!({"op": "runStorage", "directory": first}));
    let there = ask(json!({"op": "runStorage", "directory": second}));
    assert_eq!(from(&here, "a.litzsim")["fileState"], "present");
    assert_eq!(from(&there, "b.litzsim")["fileState"], "present");
    let unknown = from(&here, "b.litzsim");
    assert_eq!(unknown["fileState"], "unknown");
    assert_eq!(unknown["lastRuns"], json!([b]));
    assert_eq!(unknown["folderId"], from(&there, "b.litzsim")["folderId"]);
    assert_ne!(unknown["folderId"], from(&here, "a.litzsim")["folderId"]);
    let listed = folder.run(&["clear", "first"], true);
    assert_eq!(listed["removeRuns"], 1);
    assert_eq!(from(&listed, "a.litzsim")["remove"], json!([a[0]]));

    // The link moves to another disk that holds a copy, or to nothing, after the
    // user confirmed. The copy has the same IDs but is not what was shown.
    let copy = spare.join("a");
    fs::create_dir(&copy).unwrap();
    for id in &a {
        fs::create_dir(copy.join(id)).unwrap();
        for entry in fs::read_dir(disk.join("a").join(id)).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), copy.join(id).join(entry.file_name())).unwrap();
        }
    }
    let run = from(&here, "a.litzsim")["removable"][1].clone();
    assert_eq!(run["runId"], a[0]);
    let clear = json!({"op": "clearRuns", "file": first.join("a.litzsim"), "keepLast": true,
        "confirmed": [{"runId": run["runId"], "identity": run["identity"]}]});
    let before = [stored_files(&disk), stored_files(&spare)];
    unlink_folder(&first.join("runs"));
    link_folder(&spare, &first.join("runs"));
    let moved = ask(clear.clone());
    assert_eq!(moved["removed"], json!([]));
    assert_eq!(moved["left"][0]["reason"], "changed");
    unlink_folder(&first.join("runs"));
    let absent = folder.0.join("absent");
    fs::create_dir(&absent).unwrap();
    link_folder(&absent, &first.join("runs"));
    fs::remove_dir(&absent).unwrap();
    assert_eq!(ask(clear.clone())["error"]["code"], "ioError");
    let broken = ask(json!({"op": "runStorage", "directory": first}));
    assert_eq!(broken["error"]["code"], "ioError");
    assert_eq!([stored_files(&disk), stored_files(&spare)], before);

    // With the link back where it was, only the confirmed run goes.
    unlink_folder(&first.join("runs"));
    link_folder(&disk, &first.join("runs"));
    assert_eq!(ask(clear)["removed"], json!([a[0]]));
    let gone = Path::new("a").join(&a[0]);
    assert_eq!(stored_files(&disk), without_runs(&before[0], &[&gone]));

    // Links below `runs`, and results kept under another circuit's name.
    let runs = second.join("runs");
    link_folder(&copy, &runs.join("linked"));
    link_folder(&copy.join(&a[0]), &runs.join("b").join("20260101-000000"));
    fs::create_dir(runs.join("renamed")).unwrap();
    write_run(
        &runs.join("renamed"),
        "20260101-000000",
        "b.litzsim",
        "completed",
        1.0,
    );
    let before = [stored_files(&disk), stored_files(&spare)];
    let listed = folder.run(&["clear", "second", "--include-last"], true);
    let mut problems: Vec<_> = listed["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["folder"].as_str().unwrap(),
                p["error"]["code"].as_str().unwrap(),
            )
        })
        .collect();
    problems.sort_unstable();
    assert_eq!(
        problems,
        [
            ("b", "runFolderLinked"),
            ("linked", "runFolderLinked"),
            ("renamed", "runFolderMismatch"),
        ]
    );
    assert_eq!(listed["removeRuns"], 2);
    for name in ["linked", "renamed"] {
        let request = json!({"op": "clearRuns", "file": second.join(format!("{name}.litzsim")),
            "confirmed": [{"runId": a[0], "identity": "1-1"},
                {"runId": "20260101-000000", "identity": "1-1"}], "keepLast": false});
        let refused = ask(request);
        assert!(
            refused["removed"].as_array().is_none_or(Vec::is_empty),
            "{refused}"
        );
    }
    assert_eq!([stored_files(&disk), stored_files(&spare)], before);
    for link in [runs.join("linked"), runs.join("b").join("20260101-000000")] {
        unlink_folder(&link);
    }
    unlink_folder(&first.join("runs"));
    unlink_folder(&second.join("runs"));
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn serve_shared_id_from_single_and_batch() {
    check_shared_run_id(false);
}

#[test]
fn serve_shared_id_reissued_after_delete() {
    check_shared_run_id(true);
}

fn check_shared_run_id(delete_first: bool) {
    // A second boundary can separate admissions. Only compare actual matching IDs,
    // with a fresh connection and folders so no earlier collision can mask a bug.
    for _ in 0..8 {
        let folder = TestDirectory::new("serve-shared-id");
        let (mut serve, mut input, mut output) = folder.serve();
        let mut request = |value: Value| -> Value {
            writeln!(input, "{value}").unwrap();
            let mut line = String::new();
            output.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap()
        };
        let [red, blue] = ["Red", "Blue"].map(|name| {
            let dir = folder.0.join(name);
            std::fs::create_dir(&dir).unwrap();
            let file = dir.join(format!("{name}.litzsim"));
            let mut doc: Value =
                serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
            doc["parts"]["V1"]["parameters"]["voltage_V"] =
                json!(if name == "Red" { 3 } else { 9 });
            if delete_first && name == "Red" {
                doc["simulation"]["stopTime_s"] = json!(100_000.0);
                doc["simulation"]["outputStep_s"] = json!(1.0);
            }
            std::fs::write(&file, doc.to_string()).unwrap();
            let opened = request(json!({"op":"inspect","file":file}));
            assert_eq!(opened["ok"], true, "{opened}");
            json!({"op":"start","file":file,"document":opened["document"],
                "expectedRevision":opened["revision"]})
        });
        let wait = |request: &mut dyn FnMut(Value) -> Value,
                    query: Value,
                    field: &str,
                    expected: Value| {
            let deadline = std::time::Instant::now() + SOLVER_WAIT_TIMEOUT;
            loop {
                let reply = request(query.clone());
                assert_eq!(reply["ok"], true, "{reply}");
                if reply[field] == expected {
                    break reply;
                }
                assert!(std::time::Instant::now() < deadline, "{reply}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let first = request(red);
        let id = first["runId"].as_str().expect("Red run ID");
        let red_dir = folder.0.join("Red");
        let blue_dir = folder.0.join("Blue");
        let red_request = |op: &str| json!({"op":op,"directory":red_dir,"runId":id});
        let second = if delete_first {
            assert_eq!(request(red_request("stop"))["ok"], true);
            wait(
                &mut request,
                red_request("status"),
                "state",
                json!("canceled"),
            );
            assert_eq!(request(red_request("delete"))["ok"], true);
            assert_eq!(
                request(json!({"op":"status","runId":id}))["error"]["code"],
                "unknownRun"
            );
            request(blue)
        } else {
            let mut batch = blue;
            batch["op"] = json!("batchStart");
            batch["batch"] = json!({"version":1,
                "targets":{"v":{"op":"setParameter","id":"V1","key":"voltage_V"}},
                "cases":[{"caseId":"one","values":{"v":9}}],
                "measures":[{"id":"v","stat":"ripple","channel":"VC_V","from_s":0,"to_s":0.004}]});
            let started = request(batch);
            let poll = json!({"op":"batchStatus","batchId":started["batchId"]});
            let done = wait(&mut request, poll, "done", json!(true));
            let red = wait(
                &mut request,
                red_request("status"),
                "state",
                json!("completed"),
            );
            assert_eq!(red["circuit"], "Red.litzsim");
            done["rows"][0].clone()
        };
        let other = second["runId"].as_str().expect("Blue run ID");
        if id != other {
            drop(input);
            assert!(serve.wait().unwrap().success());
            continue;
        }
        let query = json!({"op":"status","directory":blue_dir,"runId":id});
        let blue = wait(&mut request, query, "state", json!("completed"));
        assert_eq!(blue["circuit"], "Blue.litzsim");
        let replies = [
            "status", "stop", "nameRun", "pin", "unpin", "wave", "measure", "delete",
        ]
        .map(|op| {
            request(
                json!({"op":op,"runId":id,"name":"sample","channels":["VC_V"],
                "from_s":0,"to_s":0.004,"pixels":100}),
            )
        });
        drop(input);
        assert!(serve.wait().unwrap().success());
        assert_eq!(
            red_dir.join("runs/Red").join(id).is_dir(),
            !delete_first,
            "status: {}, delete: {}",
            replies[0],
            replies[7]
        );
        assert!(
            blue_dir.join("runs/Blue").join(id).is_dir(),
            "status: {}, delete: {}",
            replies[0],
            replies[7]
        );
        for reply in replies {
            assert_eq!(reply["error"]["code"], "ambiguousRunId", "{reply}");
            assert_eq!(reply["error"]["targetId"], id);
        }
        return;
    }
    panic!("could not obtain two matching run IDs");
}

#[test]
fn serve_batch_validates_ranges_and_stops_before_next_admission() {
    let folder = TestDirectory::new("serve-batch");
    let (mut serve, mut input, mut output) = folder.serve();
    let mut request = |json: Value| -> Value {
        writeln!(input, "{json}").unwrap();
        let mut response = String::new();
        output.read_line(&mut response).unwrap();
        serde_json::from_str(&response).unwrap()
    };
    for step in ["0", "-1", "0.13", "NaN", "1e-10"] {
        assert_eq!(
            request(json!({"op":"sweepValues","range":["0","0.3",step]}))["ok"],
            false
        );
    }
    assert_eq!(
        request(json!({"op":"sweepValues","range":["0","0.3","0.1"]}))["values"],
        json!([0.0, 0.1, 0.2, 0.3])
    );
    assert_eq!(
        request(json!({"op":"sweepValues","range":["0.91","0.95","0.01"]}))["values"],
        json!([0.91, 0.92, 0.93, 0.94, 0.95])
    );
    assert_eq!(
        request(json!({"op":"sweepValues","range":[".3",".0","-1e-1"]}))["values"],
        json!([0.3, 0.2, 0.1, 0.0])
    );
    assert_eq!(
        request(json!({"op":"sweepValues","text":"4, 3, 4"}))["values"],
        json!([4.0, 3.0, 4.0])
    );
    assert_eq!(
        request(json!({"op":"sweepValues","text":"4,,3"}))["ok"],
        false
    );

    let file = folder.0.join("rc.litzsim");
    let source = include_bytes!("../../../examples/rc.litzsim");
    std::fs::write(&file, source).unwrap();
    let mut working: Value = serde_json::from_slice(source).unwrap();
    working["simulation"]["stopTime_s"] = json!(100_000.0);
    working["simulation"]["outputStep_s"] = json!(1.0);
    let inspection = request(json!({"op":"inspect","document":working}));
    let jobs = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).max(1));
    let cases: Vec<_> = (0..=jobs)
        .map(|i| json!({"caseId":format!("c{i}"), "values":{"v":i+3}}))
        .collect();
    let mut start = json!({
        "op":"batchStart", "file":file, "document":working, "expectedRevision":"stale",
        "batch":{"version":1,"targets":{"v":{"op":"setParameter","id":"V1","key":"voltage_V"}},
            "cases":cases,
            "measures":[{"id":"v","stat":"ripple","channel":"VC_V","from_s":0,"to_s":1}]}
    });
    assert_eq!(request(start.clone())["error"]["code"], "revisionConflict");
    start["expectedRevision"] = inspection["revision"].clone();
    let id = request(start)["batchId"].clone();
    let deadline = std::time::Instant::now() + SOLVER_WAIT_TIMEOUT;
    let mut stopped = false;
    loop {
        let status = request(json!({"op":"batchStatus","batchId":id}));
        assert_eq!(status["ok"], true, "{status}");
        if status["done"] == true {
            assert!(stopped);
            for i in 0..jobs {
                assert_eq!(status["rows"][i]["status"], "canceled", "{status}");
                assert_eq!(status["rows"][i]["caseId"], format!("c{i}"));
            }
            assert_eq!(status["rows"][jobs]["status"], "skipped");
            assert!(status["rows"][jobs]["runId"].is_null());
            break;
        }
        if !stopped && status["running"].as_array().unwrap().len() == jobs {
            assert_eq!(status["running"], json!((0..jobs).collect::<Vec<_>>()));
            let conflict = folder.run(&["start", "rc.litzsim"], false);
            assert_eq!(conflict["error"]["code"], "runInProgress");
            assert_eq!(status["current"]["stopTime"], 100_000.0);
            assert_eq!(request(json!({"op":"batchStop","batchId":id}))["ok"], true);
            stopped = true;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(std::fs::read(file).unwrap(), source);
    drop(input);
    assert!(serve.wait().unwrap().success());
}

#[test]
fn step_response_shares_metrics_and_reuses_only_matching_completed_baselines() {
    let folder = TestDirectory::new("step-response");
    let file = folder.0.join("buck.litzsim");
    let source = include_bytes!("../../../examples/buck-ac-sweep.litzsim");
    std::fs::write(&file, source).unwrap();
    let doc: Value = serde_json::from_slice(source).unwrap();
    let cli = folder.run(&["step-response", "buck.litzsim"], true);
    let exe = if cfg!(windows) {
        let copy = folder.0.join("engine.exe");
        std::fs::copy(env!("CARGO_BIN_EXE_litzsim"), &copy).unwrap();
        copy
    } else {
        PathBuf::from(env!("CARGO_BIN_EXE_litzsim"))
    };
    let mut serve = folder
        .command_for(&exe)
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = serve.stdin.take().unwrap();
    let mut output = BufReader::new(serve.stdout.take().unwrap());
    let mut request = |value: Value| -> Value {
        writeln!(input, "{value}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let preview = request(json!({"op":"stepResponsePreview","document":doc}));
    assert_eq!(
        preview,
        folder.run(&["step-response", "buck.litzsim", "--preview"], true)
    );
    assert_eq!(preview["loops"][0]["defaultChannel"], "VC_V");
    let mut start =
        json!({"op":"stepResponseStart","file":file,"document":doc,"expectedRevision":"stale"});
    assert_eq!(request(start.clone())["error"]["code"], "revisionConflict");
    start["expectedRevision"] = preview["revision"].clone();
    start["settings"] = json!([]);
    assert_eq!(request(start.clone())["error"]["code"], "invalidRequest");
    let mut before = Value::Null;
    for case in [
        "single",
        "compare",
        "invalid",
        #[cfg(windows)]
        "replace",
        "stop",
    ] {
        let mut settings =
            json!({"compareOps":[{"op":"setParameter","id":"PI","key":"ki","value":62.5}]});
        match case {
            "single" => settings = json!({}),
            "compare" => settings["averages"] = json!(true),
            "invalid" => settings["compareOps"][0]["key"] = json!("initialIntegral"),
            #[cfg(windows)]
            "replace" => {
                // Windows keeps returning the original path for the running serve process.
                std::fs::rename(&exe, folder.0.join("old.exe")).unwrap();
                let mut bytes = std::fs::read(env!("CARGO_BIN_EXE_litzsim")).unwrap();
                bytes.extend_from_slice(b"build B");
                std::fs::write(&exe, bytes).unwrap();
            }
            "stop" => settings["duration_s"] = json!(100),
            _ => unreachable!(),
        }
        start["settings"] = settings;
        let accepted = request(start.clone());
        assert_eq!(accepted["ok"], true, "{accepted}");
        let id = &accepted["stepId"];
        let deadline = std::time::Instant::now() + SOLVER_WAIT_TIMEOUT;
        let mut stopped = false;
        let result = loop {
            let status = request(json!({"op":"stepResponseStatus","stepId":id}));
            assert_eq!(status["stepId"], *id, "{status}");
            if status["rows"][0]["reused"] == true {
                assert!(status["rows"][0]["runDirectory"].is_null());
            }
            if status["done"] == true {
                break status;
            }
            if case == "stop" && !stopped && status["rows"][0]["status"] == "running" {
                assert_eq!(request(start.clone())["error"]["code"], "runInProgress");
                assert_eq!(
                    request(json!({"op":"stepResponseStop","stepId":id}))["ok"],
                    true
                );
                stopped = true;
            }
            assert!(std::time::Instant::now() < deadline, "{status}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let a = &result["rows"][0];
        let b = &result["rows"][1];
        match case {
            "single" => {
                let status = request(json!({"op":"status","runId":a["runId"]}));
                assert_eq!(status["circuit"], "buck.litzsim", "{status}");
                assert_eq!(a["peak"], cli["rows"][0]["peak"]);
                assert!(a["peak"].is_number() && a.get("averages").is_none());
                before = a.clone();
                assert_eq!(
                    request(json!({"op":"delete","directory":folder.0,"runId":a["runId"]}))["ok"],
                    true
                );
            }
            "compare" | "invalid" => {
                assert_eq!(a["runId"], before["runId"]);
                assert_eq!(a["runDirectoryReason"], "pruned");
                assert!(a["runDirectory"].is_null());
                assert_eq!(a["peak"], before["peak"]);
                if case == "compare" {
                    assert_eq!(result["stepOk"], true);
                    assert_eq!(a["averages"].as_array().unwrap().len(), 400);
                    assert_eq!(a["preAverages"].as_array().unwrap().len(), 45);
                    assert_eq!(b["peakAtEnd"], true);
                    assert_eq!(result["applyOps"], start["settings"]["compareOps"]);
                } else {
                    assert_eq!(result["stepOk"], false);
                    assert!(a.get("averages").is_none() && b.get("peak").is_none());
                    assert_eq!(b["stage"], "candidate");
                    assert_eq!(result["applyOps"], json!([]));
                }
            }
            #[cfg(windows)]
            "replace" => {
                use sha2::{Digest, Sha256};
                assert_eq!(result["stepOk"], true);
                assert_ne!(a["runId"], before["runId"]);
                let hash = Sha256::digest(std::fs::read(&exe).unwrap());
                for row in [a, b] {
                    assert_ne!(row["reused"], true);
                    let dir = Path::new(row["runDirectory"].as_str().unwrap());
                    let record: Value =
                        serde_json::from_slice(&std::fs::read(dir.join("case.json")).unwrap())
                            .unwrap();
                    assert_eq!(record["build"]["sha256"], format!("{hash:x}"));
                }
            }
            "stop" => {
                assert!(stopped);
                assert_eq!(a["status"], "canceled");
                assert_ne!(a["runId"], before["runId"]);
                assert!(a.get("peak").is_none() && b.get("peak").is_none());
            }
            _ => unreachable!(),
        }
    }
    drop(input);
    assert!(serve.wait().unwrap().success());
    assert_eq!(std::fs::read(file).unwrap(), source);
}

#[test]
fn serve_ac_sweep_preview_stop_and_saved_results() {
    let folder = TestDirectory::new("serve-ac-sweep");
    let file = folder.0.join("buck.litzsim");
    let disk = include_bytes!("../../../examples/rc.litzsim");
    std::fs::write(&file, disk).unwrap();
    let source = include_bytes!("../../../examples/buck-ac-sweep.litzsim");
    let mut buck: Value = serde_json::from_slice(source).unwrap();
    // Fold the sampler without the PWM and vary its independent clock below.
    buck["parts"]["ZOH_V"]["parameters"]["soc"] =
        json!({"mode":"fixed","frequency_Hz":10000,"phase_deg":0});
    let (mut serve, mut input, mut output) = folder.serve();
    let mut request = |value: Value| -> Value {
        writeln!(input, "{value}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let empty = request(
        json!({"op":"acSweepPreview","document":serde_json::from_slice::<Value>(disk).unwrap()}),
    );
    assert_eq!(empty["candidates"], json!({}));
    assert!(empty.get("error").is_none());
    let mut preview = json!({"op":"acSweepPreview","document":buck,"settings":{"blockId":"INJ"}});
    let info = request(preview.clone());
    assert_eq!(info["candidates"], json!({"INJ":null}));
    assert_eq!(info["channels"]["VC_V"], "V");
    assert_eq!(
        info["channels"]["INJ_in"],
        info["selection"]["signals"]["INJ_in"]["unit"]
    );
    assert_eq!(info["reference_Hz"], 10000.);
    assert_eq!(info["count"], 21);
    let folded = request(
        json!({"op":"apply","document":buck,"expectedRevision":info["revision"],
        "ops":[{"op":"createSubcircuit","ids":["INJ","ZOH_V"],"name":"Loop"}]}),
    );
    let mut nested = folded["document"].clone();
    assert_eq!(
        request(json!({"op":"acSweepPreview","document":nested,"settings":{"blockId":"X1/INJ"}}))["count"],
        21,
        "{folded}"
    );
    nested["parts"]["X1"]["state"] = json!("disabled");
    assert_eq!(
        request(json!({"op":"acSweepPreview","document":nested}))["candidates"],
        json!({"X1/INJ":"disabled"})
    );
    preview["document"]["parts"]["ZOH_V"]["parameters"]["soc"]["frequency_Hz"] = json!(500);
    let low = request(preview.clone());
    assert_eq!(low["defaults"]["from_Hz"], 5., "{low}");
    assert_eq!(low["defaults"]["to_Hz"], 50.);
    assert_eq!(low["count"], 21);
    preview["settings"]["from_Hz"] = json!(50);
    assert_eq!(request(preview)["count"], 1);
    let target = json!({"target":{"blockId":"PI"},"from_Hz":100,"to_Hz":400,"points":3});
    let grid = request(json!({"op":"acSweepPreview","document":buck,"settings":target}));
    assert_eq!(grid["count"], 3);
    assert_eq!(grid["frequencies_Hz"][0], 100.);
    assert!((grid["frequencies_Hz"][1].as_f64().unwrap() - 200.).abs() < 1e-9);
    assert_eq!(grid["frequencies_Hz"][2], 400.);
    assert_eq!(grid["selection"]["selected"]["kind"], "loopGain");
    let mut conflict = target.clone();
    conflict["perDecade"] = json!(10);
    assert_eq!(
        request(json!({"op":"acSweepPreview","document":buck,"settings":conflict}))["error"]["code"],
        "invalidRequest"
    );
    let partial = json!({"blockId":"INJ","from_Hz":4000,"to_Hz":5000,"points":2});
    let band = request(json!({"op":"acSweepPreview","settings":partial,"document":buck}));
    assert_eq!(band["frequencyOutOfRange"], json!([5000.]));
    assert_eq!(band["error"]["path"], "/settings/to_Hz");
    let mut start = json!({"op":"acSweepStart","file":file,"document":buck,"expectedRevision":"stale","settings":partial});
    assert_eq!(request(start.clone())["error"]["code"], "revisionConflict");
    start["expectedRevision"] = info["revision"].clone();
    assert_eq!(request(start.clone())["error"]["code"], "invalidGrid");
    assert!(!folder.0.join("runs").exists());
    for (stage, settings) in [
        ("startup", json!({"blockId":"INJ","jobs":1})),
        (
            "high",
            json!({"blockId":"INJ","jobs":1,"peak":0.05,"from_Hz":10,"to_Hz":1000}),
        ),
        ("target", target),
        (
            "complete",
            json!({"blockId":"INJ","from_Hz":100,"to_Hz":400,"points":3}),
        ),
    ] {
        start["settings"] = settings;
        let accepted = request(start.clone());
        assert_eq!(accepted["ok"], true, "{accepted}");
        let id = &accepted["sweepId"];
        let deadline = std::time::Instant::now() + SOLVER_WAIT_TIMEOUT;
        let mut stopped = false;
        let mut seq = 0;
        let result = loop {
            let status = request(json!({"op":"acSweepStatus","sweepId":id}));
            assert!(status.get("measuredDocument").is_none());
            assert_eq!(status["ok"], true, "{status}");
            let event = &status["event"];
            assert!(event["seq"].as_u64().unwrap() >= seq);
            seq = event["seq"].as_u64().unwrap();
            assert_eq!(event["totalPoints"], status["settings"]["points"]);
            assert!(event["highPoints"].as_u64().unwrap() > 0);
            if status["done"] == true {
                break status;
            }
            if !stopped && event["type"] == stage && matches!(stage, "startup" | "high") {
                assert_eq!(status["summary"]["phaseMarginStatus"], "unchecked");
                assert_eq!(request(start.clone())["error"]["code"], "runInProgress");
                let listed = request(json!({"op":"runs","file":file,"sweeps":true}));
                assert_eq!(listed["sweeps"][0]["sweepId"], *id);
                assert_eq!(listed["sweeps"][0]["state"], "running");
                assert_eq!(
                    request(
                        json!({"op":"acResponse","file":file,"sweepId":id,"pair":{"output":"INJ_in","reference":"INJ_out"}})
                    )["error"]["code"],
                    "sweepNotReady"
                );
                assert_eq!(
                    request(json!({"op":"acSweepStop","sweepId":id}))["ok"],
                    true
                );
                stopped = true;
            }
            assert!(std::time::Instant::now() < deadline, "{status}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(result["baseRevision"], info["revision"]);
        assert_eq!(result["event"]["type"], result["state"]);
        if matches!(stage, "startup" | "high") {
            assert!(stopped);
            assert_eq!(result["state"], "canceled");
            assert_eq!(
                result["rows"].as_array().unwrap().len(),
                if stage == "startup" { 0 } else { 11 }
            );
        } else {
            assert_eq!(result["state"], "completed", "{result}");
            let response = request(
                json!({"op":"acResponse","file":file,"sweepId":id,"pair":{"output":"L1_A","reference":"PI_out"}}),
            );
            let sweep = &response["sweep"];
            assert_eq!(sweep["baseRevision"], info["revision"], "{response}");
            assert!(sweep["rows"][0]["gain_dB"].is_number());
            assert_eq!(sweep["summary"]["phaseMarginStatus"], "notApplicable");
            assert_eq!(sweep["selection"]["selected"]["kind"], "custom");
            assert!(sweep.get("measuredDocument").is_none());
            assert_eq!(std::fs::read(&file).unwrap(), disk);
            if stage == "complete" {
                std::fs::write(&file, buck.to_string()).unwrap();
                let cli = folder.run(
                    &[
                        "ac-sweep",
                        "buck.litzsim",
                        "--inject",
                        "INJ",
                        "--loop",
                        "--from-hz",
                        "100",
                        "--to-hz",
                        "400",
                        "--points",
                        "3",
                    ],
                    true,
                );
                assert_eq!(result["summary"], cli["summary"]);
                assert_eq!(result["rows"], cli["rows"]);
            }
        }
        let list = request(json!({"op":"runs","file":file,"sweeps":true}));
        let entry = list["sweeps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["sweepId"] == *id)
            .unwrap();
        for k in ["summary", "blockId", "startedAt", "state", "gains"] {
            assert_eq!(entry[k], result[k]);
        }
        let saved = request(json!({"op":"runs","file":file,"sweepId":id}));
        assert!(saved["sweep"].get("measuredDocument").is_none());
        for k in ["rows", "extra", "event", "summary", "state", "baseRevision"] {
            assert_eq!(saved["sweep"][k], result[k], "{k}")
        }
        assert!(
            result["rows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r.get("spectrum").is_none() && r.get("runId").is_none())
        );
    }
    start["settings"] = json!({"blockId":"INJ","jobs":1});
    let uncollected = request(start);
    drop(input);
    assert!(serve.wait().unwrap().success());
    let after_close = folder.run(
        &[
            "runs",
            "buck.litzsim",
            "--sweep",
            uncollected["sweepId"].as_str().unwrap(),
        ],
        true,
    );
    assert_eq!(after_close["sweep"]["state"], "canceled");
}

#[test]
fn ac_sweep_target_checks_each_projected_pair_and_held_command() {
    let folder = TestDirectory::new("multi-response");
    let file = "inner.litzsim";
    std::fs::write(
        folder.0.join(file),
        include_bytes!("../../../examples/buck-dual-loop.litzsim"),
    )
    .unwrap();
    // The window check belongs to each selected response.
    let sweep = folder.run(
        &[
            "ac-sweep",
            file,
            "--block",
            "PI_I",
            "--from-hz",
            "7100",
            "--to-hz",
            "7100",
            "--points",
            "1",
        ],
        true,
    );
    assert_eq!(sweep["rows"][0]["windowDelta"].as_array().unwrap().len(), 2);
    assert_eq!(sweep["rows"][0]["warnings"], json!([]));
    assert!(sweep["operatingPoint"]["value"].is_number());
    let response = |file: &str, sweep: &Value, output: &str, reference: &str| {
        folder.run(
            &[
                "ac-response",
                file,
                "--sweep",
                sweep["sweepId"].as_str().unwrap(),
                "--output",
                output,
                "--reference",
                reference,
            ],
            true,
        )["sweep"]
            .take()
    };
    let plant = response(file, &sweep, "CS_out", "PI_I_out");
    let windows = plant["rows"][0]["windowDelta"].as_array().unwrap();
    assert_eq!(
        plant["rows"][0]["reasons"]
            .as_array()
            .unwrap()
            .contains(&json!("unsettled")),
        windows
            .iter()
            .any(|d| d[0].as_f64().unwrap() > 0.08 || d[1].as_f64().unwrap() > 0.8)
    );
    assert_eq!(plant["rows"][0]["id"], sweep["rows"][0]["id"]);
    let inner = folder.run(
        &[
            "tuning-candidates",
            file,
            "--sweep",
            sweep["sweepId"].as_str().unwrap(),
            "--expect",
            sweep["baseRevision"].as_str().unwrap(),
        ],
        true,
    );
    assert_eq!(inner["candidates"][0]["blockId"], "PI_I");
    assert_eq!(inner["advisory"], "sampledRipple");
    assert!(!inner.to_string().contains("TuneRef"));

    let check_outer = |file: &str| {
        let result = folder.run(
            &[
                "ac-sweep",
                file,
                "--pin",
                "ERR_I.in1",
                "--from-hz",
                "4000",
                "--to-hz",
                "4000",
                "--peak",
                "0.06",
            ],
            true,
        );
        result
    };
    let outer = check_outer(file);
    let row = &outer["rows"][0];
    assert_eq!(row["sampleAt"], "ERR_I.in1");
    assert_eq!(row["warnings"], json!([]));
    let read = |stem: &str, result: &Value| -> Value {
        let path = folder.0.join(format!(
            "runs/{stem}/sweeps/{}.json",
            result["sweepId"].as_str().unwrap()
        ));
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    // Reconstruct the complex quotient independently from the actual PI hold.
    let stored = read("inner", &outer);
    let phasor = |z: &Value| (z[0].as_f64().unwrap(), z[1].as_f64().unwrap());
    let (a, b) =
        phasor(&stored["rows"][0]["heldSpectrum"][outer["settings"]["input"].as_str().unwrap()][0]);
    let (c, d) =
        phasor(&stored["rows"][0]["spectrum"][outer["settings"]["output"].as_str().unwrap()][0]);
    let gain = 20. * (c.hypot(d) / a.hypot(b)).log10();
    let phase = (a * d - b * c).atan2(a * c + b * d).to_degrees();
    assert!((row["gain_dB"].as_f64().unwrap() - gain).abs() < 1e-6);
    assert!((row["phase_deg"].as_f64().unwrap() - phase).abs() < 1e-6);
    assert!((gain + 14.580992827).abs() <= 0.2 && (phase + 108.567066212).abs() <= 2.);
    // The inner PI now reads a delayed error. A missing hold must fail
    // rather than silently switching the denominator to a continuous one.
    let mut sampled: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    sampled["parts"]["S_ERR"] = json!({
        "type":"sampler", "parameters":{"soc":{"mode":"pwm","pwm":"PWM","position":0.5}},
        "record":{"output":true}
    });
    sampled["parts"]["ZOH_I"]["record"] = json!({"output":true});
    sampled["nets"]["current_error"] = json!(["ERR_I.out", "S_ERR.in"]);
    sampled["nets"]["sampled_error"] = json!(["S_ERR.out", "PI_I.in"]);
    let file = "sampled.litzsim";
    std::fs::write(folder.0.join(file), sampled.to_string()).unwrap();
    let delayed = check_outer(file);
    assert_eq!(delayed["state"], "failed");
    assert_eq!(delayed["error"]["code"], "responseUnavailable");

    let file = "variable.litzsim";
    let mut variable: Value =
        serde_json::from_str(include_str!("../../../examples/clllc-current-loop.litzsim")).unwrap();
    variable["parts"]["FREQ_MON"] = json!({"type":"voltageProbe","parameters":{}});
    variable["nets"]["freq"] = json!(["PI.out", "PWM.frequency", "FREQ_MON.p"]);
    std::fs::write(folder.0.join(file), variable.to_string()).unwrap();
    let plant = folder.run(
        &[
            "ac-sweep",
            file,
            "--block",
            "PI",
            "--output",
            "CS_out",
            "--reference",
            "PI_out",
            "--from-hz",
            "4000",
            "--to-hz",
            "4000",
        ],
        true,
    );
    assert_eq!(plant["state"], "completed");
    assert_eq!(plant["reasons"], json!([]));
    // The PWM sees only a few Hz per 12 mA at 4 kHz. Amplify both
    // sizes before accepting a stationary but grid-locked response.
    assert!(plant["rows"][0]["peak"].as_f64().unwrap() > 0.024);
    assert_eq!(plant["rows"][0]["reasons"], json!([]));
    // Replay the measured 4 kHz command from the eight-cycle feedback
    // experiment. Keep all slots equal to isolate the 13 dB diagnostic.
    let mut replay = read("variable", &plant);
    let u = json!(vec![[-30.92165771319541, 1.4698409191342496]; 4]);
    let y = json!(vec![[0.01096400561584, -0.00294676709618]; 4]);
    replay["rows"] = json!([{"id":"g1","frequency_Hz":4000.,"peak":0.12007855,
        "reasons":[],"warnings":[],"spectrum":{"FREQ_MON":u,"PI_out":u,"ERR_out":y,"CS_out":y},
        "heldSpectrum":{},"residualRms":{"PI_out":10.29228346664,"FREQ_MON":10.29228346664}}]);
    let path = folder.0.join(format!(
        "runs/variable/sweeps/{}.json",
        plant["sweepId"].as_str().unwrap()
    ));
    std::fs::write(path, replay.to_string()).unwrap();
    let plant = response(file, &plant, "CS_out", "PI_out");
    assert_eq!(plant["rows"][0]["warnings"], json!(["weakCommand"]));
    assert!(
        plant["rows"][0]["commandSnr_dB"]["PI_out"]
            .as_f64()
            .unwrap()
            < 13.
    );
    for (output, reference) in [("CS_out", "FREQ_MON"), ("FREQ_MON", "ERR_out")] {
        let probe = response(file, &plant, output, reference);
        assert_eq!(
            probe["selection"]["signals"]["FREQ_MON"]["pin"],
            "FREQ_MON.p"
        );
        assert_eq!(probe["rows"][0]["warnings"], plant["rows"][0]["warnings"]);
        assert_eq!(
            probe["rows"][0]["commandSnr_dB"]["FREQ_MON"],
            plant["rows"][0]["commandSnr_dB"]["PI_out"]
        );
    }

    // The startup ripple is stationary. A weak phase command at 30 kHz
    // must still carry both the physical reason and the grid diagnostic.
    let phase = folder.run(
        &[
            "ac-sweep",
            file,
            "--pin",
            "PWM.phase",
            "--peak",
            "2",
            "--output",
            "CS_out",
            "--from-hz",
            "30000",
            "--to-hz",
            "30000",
        ],
        true,
    );
    assert_eq!(phase["state"], "completed");
    assert_eq!(phase["reasons"], json!([]));
    let row = &phase["rows"][0];
    assert_eq!(row["sampleAt"], "PWM.phase");
    assert_eq!(row["reasons"], json!(["unsettled", "amplitude"]));
    assert!(
        row["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("gridSensitivity"))
    );
    assert!(row["sizeDelta"][0].as_f64().unwrap() > 0.12);

    let file = "direct.litzsim";
    let mut buck: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    buck["parts"]["AD"] = json!({"type":"acInjection","parameters":{}});
    buck["parts"]["POST"] = json!({"type":"voltageProbe","parameters":{}});
    buck["nets"]["duty"] = json!(["PI.out", "AD.in"]);
    buck["nets"]["post"] = json!(["AD.out", "PWM.duty", "POST.p"]);
    std::fs::write(folder.0.join(file), buck.to_string()).unwrap();
    // #834: each single period is checked against its own converged
    // 8-period two-amplitude reference (40 ms startup and 40 ms wait).
    let plant_at = |pin: &str, output: &str, reference: &str, from: &str| {
        folder.run(
            &[
                "ac-sweep",
                file,
                "--pin",
                pin,
                "--output",
                output,
                "--reference",
                reference,
                "--from-hz",
                from,
                "--to-hz",
                "1000",
            ],
            true,
        )
    };
    for (pin, y, u, g, p) in [
        ("ZOH_V.in", "INJ_in", "PI_out", 4.539539278, -168.051270169),
        ("PWM.duty", "VC_V", "AD_out", 4.539648734, -167.967635764),
    ] {
        let single = plant_at(pin, y, u, "1000");
        let r = &single["rows"][0];
        assert!((r["gain_dB"].as_f64().unwrap() - g).abs() <= 0.2);
        assert!((r["phase_deg"].as_f64().unwrap() - p).abs() <= 0.5);
    }
    // Compare both sites at the same upper endpoint of the default grid.
    let feedback = plant_at("ZOH_V.in", "INJ_in", "PI_out", "100");
    let direct = plant_at("PWM.duty", "VC_V", "AD_out", "100");
    let probe = response(file, &direct, "VC_V", "POST");
    assert_eq!(probe["selection"]["signals"]["POST"]["pin"], "POST.p");
    let row = &probe["rows"][20];
    assert_eq!(row["sampleAt"], "PWM.duty");
    assert_eq!(row["warnings"], json!([]));
    assert_eq!(row["warnings"], direct["rows"][20]["warnings"]);
    let diff = |key: &str| {
        assert_eq!(row[key], direct["rows"][20][key]);
        row[key].as_f64().unwrap() - feedback["rows"][20][key].as_f64().unwrap()
    };
    assert!(diff("gain_dB").abs() <= 0.2);
    assert!(((diff("phase_deg") + 180.).rem_euclid(360.) - 180.).abs() <= 0.5);
    assert_eq!(row["windowDelta"], direct["rows"][20]["windowDelta"]);
    let output = response(file, &direct, "POST", "AD_out");
    assert_eq!(
        output["rows"][20]["responseAmplitude"],
        row["referenceAmplitude"]
    );

    assert!(row.get("commandSnr_dB").is_none());

    // Older spectra carried sampleAt and the warning together.
    let saved = folder
        .0
        .join("runs/direct/sweeps")
        .join(format!("{}.json", direct["sweepId"].as_str().unwrap()));
    let mut legacy: Value = serde_json::from_slice(&std::fs::read(&saved).unwrap()).unwrap();
    legacy["schemaVersion"] = json!(1);
    std::fs::write(saved, legacy.to_string()).unwrap();
    let old = folder.run(
        &[
            "ac-response",
            file,
            "--sweep",
            direct["sweepId"].as_str().unwrap(),
            "--output",
            "VC_V",
            "--reference",
            "POST",
        ],
        false,
    );
    assert_eq!(old["error"]["code"], "unsupportedSweepVersion");
}

#[test]
fn ac_sweep_measures_the_phase_a_third_leg_applies() {
    let folder = TestDirectory::new("third-leg");
    let file = "third-leg.litzsim";
    let sweep = |phase: f64, peak: &str| {
        let constant = |value: f64| json!({"type":"constant","parameters":{"value":value}});
        let nmos = json!({"type":"nmos","parameters":{"onResistance_ohm":0.001}});
        // Legs one and three put a 180 V bridge on 10 ohms.
        let circuit = json!({
            "version": 36, "layout": {},
            "simulation": {"timeStep_s": 1e-7, "stopTime_s": 1e-4},
            "parts": {
                "V": {"type":"dc","parameters":{"voltage_V":180},"record":{"current":true}},
                "G": {"type":"ground","parameters":{}},
                "R": {"type":"resistor","parameters":{"resistance_ohm":10}},
                "QA": nmos, "QB": nmos, "QE": nmos, "QF": nmos,
                "F": constant(100_000.), "P2": constant(0.), "P3": constant(phase),
                "PWM": {"type":"phaseShiftPwm","parameters":{
                    "deadTime_s":0,"minFrequency_Hz":50_000,"maxFrequency_Hz":200_000,"legs":3}}
            },
            "nets": {
                "p": ["V.p","QA.d","QE.d"], "n": ["V.n","G.ref","QB.s","QF.s"],
                "a": ["QA.s","QB.d","R.p"], "b": ["QE.s","QF.d","R.n"],
                "f": ["F.out","PWM.frequency"], "ph2": ["P2.out","PWM.phase"],
                "ph3": ["P3.out","PWM.phase3"],
                "gA": ["PWM.gateA","QA.g"], "gB": ["PWM.gateB","QB.g"],
                "gE": ["PWM.gateE","QE.g"], "gF": ["PWM.gateF","QF.g"]
            }
        });
        std::fs::write(folder.0.join(file), circuit.to_string()).unwrap();
        let args = [
            "ac-sweep",
            file,
            "--pin",
            "PWM.phase3",
            "--output",
            "V_A",
            "--peak",
            peak,
            "--from-hz",
            "1000",
            "--to-hz",
            "1000",
        ];
        let result = folder.run(&args, true);
        let row = result["rows"][0].clone();
        assert_eq!(row["sampleAt"], "PWM.phase3");
        assert_eq!(row["warnings"], json!([]));
        assert!(row["commandSnr_dB"]["TuneAc1_out"].as_f64().unwrap() > 13.);
        row
    };
    // The source feeds 18 A for phase/180 of each cycle: 0.1 A per degree.
    // The current into its positive terminal is negative.
    let row = sweep(90., "2");
    let gain = 10f64.powf(row["gain_dB"].as_f64().unwrap() / 20.);
    assert!((gain / 0.1 - 1.).abs() <= 0.01, "{gain} A/deg");
    assert!(row["phase_deg"].as_f64().unwrap().abs() > 175.);
    // The first pair crosses 180 degrees. The bridge transfer folds there,
    // so the accepted tone must shrink to the distance from the fold.
    let row = sweep(175., "20");
    let peak = row["referenceAmplitude"].as_f64().unwrap();
    assert_eq!(row["peak"], 5.);
    assert!((peak / 5. - 1.).abs() <= 0.01, "{peak} deg");
}

#[test]
fn ac_sweep_rejects_channel_collisions_before_recording_or_saving_a_summary() {
    let folder = TestDirectory::new("ac-collision");
    let mut buck: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    // A signal probe on duty must not replace the recorded error output.
    buck["parts"]["ERR_out"] = json!({"type":"voltageProbe","parameters":{}});
    buck["layout"]["ERR_out"] = json!({"x":50,"y":40});
    buck["nets"]["duty"] = json!(["PI.out", "PWM.duty", "ERR_out.p"]);
    std::fs::write(folder.0.join("buck.litzsim"), buck.to_string()).unwrap();
    let args = [
        "ac-sweep",
        "buck.litzsim",
        "--inject",
        "INJ",
        "--from-hz",
        "100",
        "--to-hz",
        "100",
        "--peak",
        "0.05",
    ];
    for mode in [
        &["--output", "ERR_out"][..],
        &["--input", "ERR_out", "--output", "VC_V"],
        &["--loop"],
    ] {
        let rejected = folder.run(&[&args[..], mode].concat(), false);
        assert_eq!(rejected["error"]["code"], "invalidCircuit");
        assert_eq!(rejected["error"]["targetId"], "ERR_out");
        assert!(!folder.0.join("runs").exists());
    }
}

#[test]
fn ac_sweep_saves_verified_coherent_bands_without_creating_waveform_runs() {
    let folder = TestDirectory::new("ac-settle");
    let file = "buck.litzsim";
    std::fs::write(
        folder.0.join(file),
        include_bytes!("../../../examples/buck-ac-sweep.litzsim"),
    )
    .unwrap();
    let run = |jobs| {
        folder.run(
            &[
                "ac-sweep",
                file,
                "--inject",
                "INJ",
                "--loop",
                "--from-hz",
                "500",
                "--to-hz",
                "1000",
                "--points",
                "12",
                "--jobs",
                jobs,
            ],
            true,
        )
    };
    let parallel = run("4");
    let serial = run("1");
    assert_eq!(parallel["state"], "completed", "{parallel}");
    for k in [
        "rows",
        "extra",
        "crossings",
        "summary",
        "basePeak",
        "operating",
    ] {
        assert_eq!(parallel[k], serial[k], "{k}");
    }
    let rows = parallel["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 12);
    assert!(
        rows.windows(2)
            .all(|p| p[0]["frequency_Hz"].as_f64() < p[1]["frequency_Hz"].as_f64())
    );
    for r in rows {
        assert_eq!(r["status"], "completed");
        assert!(r["windowDelta"][1][1].is_number() && r["sizeDelta"][1].is_number());
        assert!(r.get("spectrum").is_none() && r.get("runDirectory").is_none());
    }
    let id = parallel["sweepId"].as_str().unwrap();
    let saved = folder.run(&["runs", file, "--sweep", id], true);
    let mut expected = parallel.clone();
    expected.as_object_mut().unwrap().remove("ok");
    assert_eq!(saved["sweep"], expected);
    let runs = folder.run(&["runs", file], true);
    assert_eq!(runs["runs"], json!([]));
    let dir = folder.0.join("runs/buck/sweeps");
    let raw: Value =
        serde_json::from_slice(&std::fs::read(dir.join(format!("{id}.json"))).unwrap()).unwrap();
    assert_eq!(
        raw["rows"][0]["spectrum"]["INJ_out"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert!(!dir.join(format!("{id}.jsonl")).exists());
    assert_eq!(
        raw["measuredDocument"]["parts"]["INJ"]["type"],
        "acInjection"
    );
}

#[test]
fn ac_sweep_rejects_replaced_options_even_at_zero() {
    let folder = TestDirectory::new("ac-old");
    let file = "buck.litzsim";
    std::fs::write(
        folder.0.join(file),
        include_bytes!("../../../examples/buck-ac-sweep.litzsim"),
    )
    .unwrap();
    for arg in [
        "--cycles",
        "--settle-cycles",
        "--min-settle-s",
        "--warmup-s",
        "--per-decade",
    ] {
        let r = folder.run(
            &["ac-sweep", file, "--inject", "INJ", "--loop", arg, "0"],
            false,
        );
        assert_eq!(r["error"]["path"], format!("/settings/{arg}"));
    }
    assert!(!folder.0.join("runs").exists());
}

#[test]
fn ac_sweep_preserves_order_and_single_point_replay() {
    let folder = TestDirectory::new("ac-order");
    let file = "buck.litzsim";
    std::fs::write(
        folder.0.join(file),
        include_bytes!("../../../examples/buck-ac-sweep.litzsim"),
    )
    .unwrap();
    let run = |jobs| {
        folder.run(
            &[
                "ac-sweep",
                file,
                "--inject",
                "INJ",
                "--loop",
                "--from-hz",
                "1000",
                "--to-hz",
                "1000",
                "--jobs",
                jobs,
            ],
            true,
        )
    };
    let parallel = run("4");
    let serial = run("1");
    assert_eq!(parallel["rows"], serial["rows"]);
    assert_eq!(parallel["summary"]["phaseMarginStatus"], "unchecked");
    assert_eq!(parallel["summary"]["gainMarginStatus"], "unchecked");
    assert_eq!(parallel["crossings"], json!([]));
    let row = &parallel["rows"][0];
    assert_eq!(row["frequency_Hz"], 1000.);
    // Independent converged reference for the example at 1 kHz (#769).
    assert!((row["gain_dB"].as_f64().unwrap() + 24.315413).abs() <= 0.2);
    assert!((row["phase_deg"].as_f64().unwrap() - 142.370018).abs() <= 2.);
    let id = parallel["sweepId"].as_str().unwrap();
    let transfer = folder.run(
        &[
            "ac-response",
            file,
            "--sweep",
            id,
            "--output",
            "INJ_in",
            "--reference",
            "INJ_out",
            "--sign",
            "1",
        ],
        true,
    );
    let t = &transfer["sweep"];
    assert_eq!(t["summary"]["phaseMarginStatus"], "notApplicable");
    assert_eq!(t["summary"]["gainMarginStatus"], "notApplicable");
    assert_eq!(t["rows"][0]["gain_dB"], row["gain_dB"]);
    let delta = t["rows"][0]["phase_deg"].as_f64().unwrap() - row["phase_deg"].as_f64().unwrap();
    assert!((delta.abs() - 180.).abs() < 1e-10);
    assert_eq!(
        folder.run(&["runs", file, "--sweep", id], true)["sweep"]["rows"],
        parallel["rows"]
    );
}

#[test]
fn ac_sweep_recovers_last_whole_event_and_keeps_legacy_files_out_of_retention() {
    use std::io::Write;
    let folder = TestDirectory::new("ac-interrupted");
    let file = "buck.litzsim";
    std::fs::write(
        folder.0.join(file),
        include_bytes!("../../../examples/buck-ac-sweep.litzsim"),
    )
    .unwrap();
    let root = folder.0.join("runs/buck/sweeps");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("41.json"), r#"{"rows":[]}"#).unwrap();
    let list = || folder.run(&["runs", file, "--sweeps"], true)["sweeps"].clone();
    let mut journal = std::fs::File::create_new(root.join("42.jsonl")).unwrap();
    let mut header = json!({"sweepId":"42","schemaVersion":2,"state":"running","event":{"type":"startup","seq":1},
 "measuredDocument":{},"settings":{"mode":"loop"},"rows":[],"extra":[],"crossings":[],"summary":{"phaseMarginStatus":"unchecked"}});
    let text = header.to_string();
    journal.write_all(&text.as_bytes()[..2]).unwrap();
    assert_eq!(list(), json!([]));
    journal.write_all(&text.as_bytes()[2..]).unwrap();
    writeln!(journal).unwrap();
    header["event"] = json!({"type":"curve","seq":4});
    header["rows"] = json!([{"frequency_Hz":1,"status":"completed","gain_dB":1},{"frequency_Hz":2,"status":"failed","error":{"code":"noResponse"}},{"frequency_Hz":3,"status":"completed","gain_dB":-1}]);
    write!(journal, "{header}\n{{").unwrap();
    drop(journal);
    let saved = folder.run(&["runs", file, "--sweep", "42"], true);
    let s = &saved["sweep"];
    assert_eq!(s["state"], "incomplete");
    assert_eq!(s["event"]["seq"], 4);
    assert_eq!(s["rows"], header["rows"]);
    assert_eq!(s["crossings"], json!([]));
    assert_eq!(s["summary"]["phaseMarginStatus"], "unchecked");
    assert!(s.get("measuredDocument").is_none());
    assert_eq!(list()[0]["sweepId"], "42");
    assert_eq!(
        folder.run(&["runs", file, "--sweep", "41"], false)["error"]["code"],
        "unsupportedSweepVersion"
    );
    for i in 43..=52 {
        header["sweepId"] = json!(i.to_string());
        std::fs::write(root.join(format!("{i}.json")), header.to_string()).unwrap();
    }
    let next = folder.run(
        &[
            "ac-sweep",
            file,
            "--inject",
            "INJ",
            "--loop",
            "--from-hz",
            "1000",
            "--to-hz",
            "1000",
        ],
        true,
    );
    let latest = list();
    assert_eq!(latest.as_array().unwrap().len(), 10);
    assert_eq!(latest[0]["sweepId"], next["sweepId"]);
    assert!(!root.join("42.jsonl").exists() && !root.join("43.json").exists());
    assert!(root.join("41.json").exists());
}

#[test]
fn ac_sweep_recording_step_cannot_alias_switching_ripple_into_loop_gain() {
    let folder = TestDirectory::new("ac-alias");
    let mut buck: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    let measure = |doc: &Value| {
        let file = folder.0.join("buck.litzsim");
        let original = doc.to_string();
        std::fs::write(&file, &original).unwrap();
        let result = folder.run(
            &[
                "ac-sweep",
                "buck.litzsim",
                "--inject",
                "INJ",
                "--loop",
                "--from-hz",
                "100",
                "--to-hz",
                "100",
                "--peak",
                "0.05",
            ],
            true,
        );
        assert_eq!(std::fs::read_to_string(file).unwrap(), original);
        result["rows"][0].clone()
    };
    let full = measure(&buck);
    buck["simulation"]["outputStep_s"] = json!(0.000099);
    let coarse = measure(&buck);
    for key in [
        "gain_dB",
        "phase_deg",
        "referenceAmplitude",
        "responseAmplitude",
        "warnings",
    ] {
        assert_eq!(coarse[key], full[key], "{key}: {coarse}");
    }
    assert!(coarse.get("runDirectory").is_none());
    assert!(coarse["gain_dB"].is_number());
}

#[test]
fn ac_sweep_recording_step_cannot_bias_automatic_peak_on_error_signal() {
    let folder = TestDirectory::new("ac-error");
    let mut buck: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    buck.as_object_mut().unwrap().remove("routes");
    for key in ["parts", "layout"] {
        buck[key].as_object_mut().unwrap().remove("ZOH_V");
    }
    let nets = &mut buck["nets"];
    nets.as_object_mut().unwrap().remove("feedback");
    nets["voltage_sense"] = json!(["VS.out", "ERR.in2"]);
    nets.as_object_mut().unwrap().remove("voltage_sense_2");
    nets["error"] = json!(["ERR.out", "INJ.in"]);
    nets["injected"] = json!(["INJ.out", "PI.in"]);
    for step in [None, Some(0.0000995)] {
        if let Some(step) = step {
            buck["simulation"]["outputStep_s"] = json!(step);
        }
        std::fs::write(folder.0.join("error.litzsim"), buck.to_string()).unwrap();
        let result = folder.run(
            &[
                "ac-sweep",
                "error.litzsim",
                "--inject",
                "INJ",
                "--loop",
                "--from-hz",
                "100",
                "--to-hz",
                "100",
            ],
            true,
        );
        // Physical startup failure takes precedence over a missing peak.
        assert_eq!(result["state"], "blocked");
        assert_eq!(result["reasons"], json!(["unsettled"]));
        assert!(result["basePeak"].is_null());
    }
}

fn boost_sweep_case(folder: &TestDirectory, mut doc: Value, args: &[&str]) -> Value {
    let mut layout = json!({});
    for (i, id) in doc["parts"].as_object().unwrap().keys().enumerate() {
        layout[id] = json!({"x":8*(i%8),"y":8*(i/8)});
    }
    doc["layout"] = layout;
    std::fs::write(folder.0.join("boost.litzsim"), doc.to_string()).unwrap();
    folder.run(
        &[&["ac-sweep", "boost.litzsim", "--jobs", "3"][..], args].concat(),
        true,
    )
}

fn ac_boost() -> Value {
    json!({"version":36,"simulation":{"timeStep_s":1e-7,"stopTime_s":0.03},
    "parts":{
      "V":{"type":"dc","parameters":{"voltage_V":24}},
      "L":{"type":"inductor","parameters":{"inductance_H":0.0001,"initialCurrent_A":9.716}},
      "Q":{"type":"nmos","parameters":{}},
      "D":{"type":"diode","parameters":{},"record":{"current":true}},
      "C":{"type":"capacitor","parameters":{"capacitance_F":0.0001,"initialVoltage_V":48}},
      "R":{"type":"resistor","parameters":{"resistance_ohm":10}},
      "G":{"type":"ground","parameters":{}},
      "VC":{"type":"voltmeter","parameters":{}},
      "PWM":{"type":"dutyPwm","parameters":{"frequency_Hz":100000}},
      "CMD":{"type":"constant","parameters":{"value":0.503}}
    },"nets":{"in":["V.p","L.p"],"sw":["L.n","Q.d","D.a"],
      "out":["D.k","C.p","R.p","VC.p"],"g":["V.n","Q.s","C.n","R.n","VC.n","G.ref"],
      "duty":["CMD.out","PWM.duty"],"gate":["PWM.out","Q.g"]}})
}

#[test]
fn ac_sweep_switching_voltage_keeps_the_esr_jump() {
    let mut d = ac_boost();
    d["parts"]["C"]["parameters"]["esr_ohm"] = json!(0.05);
    let folder = TestDirectory::new("esr");
    let v = boost_sweep_case(
        &folder,
        d,
        &[
            "--net",
            "duty",
            "--output",
            "VC_V",
            "--from-hz",
            "10000",
            "--to-hz",
            "10000",
        ],
    );
    let r = &v["rows"][0];
    // Independent time-domain run with a held duty perturbation.
    assert!((r["gain_dB"].as_f64().unwrap() - 4.92).abs() < 0.2);
    assert!((r["phase_deg"].as_f64().unwrap() - 129.9).abs() < 2.);
}

fn boost_current_loop() -> Value {
    let mut d = ac_boost();
    d["parts"].as_object_mut().unwrap().remove("CMD");
    d["parts"]["CS"] = json!({"type":"currentSensor","parameters":{"gain":1}});
    d["parts"]["REF"] = json!({"type":"constant","parameters":{"value":24./4.97}});
    d["parts"]["ERR"] = json!({"type":"sum","parameters":{"inputs":"|+-","iconShape":"round"}});
    d["parts"]["PI"] = json!({"type":"pi","parameters":{"kp":0.02,"ki":20,"initialIntegral":0.503,"min":0,"max":0.9}});
    d["nets"]["duty"] = json!(["PI.out", "PWM.duty"]);
    d["nets"]["e"] = json!(["ERR.out", "PI.in"]);
    d["nets"]["ref"] = json!(["REF.out", "ERR.in1"]);
    d["nets"]["cs"] = json!(["CS.out", "FILTER.in"]);
    d["nets"]["fb"] = json!(["FILTER.out", "ERR.in2"]);
    d
}

#[test]
fn ac_sweep_switching_current_preserves_both_margins() {
    let mut d = boost_current_loop();
    d["parts"]["FILTER"] =
        json!({"type":"transferFunction","parameters":{"numerator":[1],"denominator":[3e-5,1]}});
    d["nets"]["sw"] = json!(["L.n", "Q.d", "CS.p"]);
    d["nets"]["dd"] = json!(["CS.n", "D.a"]);
    let folder = TestDirectory::new("diode-loop");
    let v = boost_sweep_case(&folder, d, &["--block", "PI", "--points", "11"]);
    let s = &v["summary"];
    assert_eq!(s["phaseMarginStatus"], "confirmed");
    // Independent 40/20 mA runs at 100/50 ns. The ascending crossing
    // has +25.67 degrees of phase, 154.33 degrees from the negative real axis.
    assert_eq!(s["gainMarginForDecrease"], false);
    for (hz, margin, direction) in [(494., 154.33, "rising"), (1271., 58.33, "falling")] {
        assert!(v["crossings"].as_array().unwrap().iter().any(|c| {
            c["status"] == "confirmed"
                && c["direction"] == direction
                && c["frequency_Hz"]
                    .as_f64()
                    .is_some_and(|f| (f / hz - 1.).abs() < 0.005)
                && c["phaseMargin_deg"]
                    .as_f64()
                    .is_some_and(|m| (m - margin).abs() < 0.5)
        }));
    }
    assert!((s["phaseMargin_deg"].as_f64().unwrap() - 58.33).abs() < 0.5);
    assert!((s["gainCrossover_Hz"].as_f64().unwrap() / 1271. - 1.).abs() < 0.005);
    assert!((s["phaseCrossover_Hz"].as_f64().unwrap() / 3935. - 1.).abs() < 0.005);
    assert!((s["gainMargin_dB"].as_f64().unwrap() - 12.76).abs() < 0.2);
}

#[test]
fn ac_sweep_slow_bus_does_not_depend_on_the_meter_name() {
    let mut d = boost_current_loop();
    d["simulation"]["stopTime_s"] = json!(0.02);
    d["parts"]["V"]["parameters"]["voltage_V"] = json!(200);
    d["parts"]["L"]["parameters"] = json!({"inductance_H":0.0005,"initialCurrent_A":5});
    d["parts"]["C"]["parameters"] = json!({"capacitance_F":0.001,"initialVoltage_V":380});
    d["parts"]["R"]["parameters"]["resistance_ohm"] = json!(160);
    d["parts"]["REF"]["parameters"]["value"] = json!(5);
    d["parts"]["PI"]["parameters"] =
        json!({"kp":0.01,"ki":30,"initialIntegral":1.-200./380.,"min":0,"max":0.95});
    d["parts"]["FILTER"] =
        json!({"type":"sampler","parameters":{"soc":{"mode":"pwm","pwm":"PWM","position":0}}});
    d["nets"]["in"] = json!(["V.p", "CS.p"]);
    d["nets"]["li"] = json!(["CS.n", "L.p"]);
    let folder = TestDirectory::new("slow-bus");
    for name in ["VC", "VBUS"] {
        let case = serde_json::from_str(&d.to_string().replace("VC", name)).unwrap();
        let v = boost_sweep_case(
            &folder,
            case,
            &["--block", "PI", "--from-hz", "10000", "--to-hz", "10000"],
        );
        assert_eq!(v["reasons"], json!(["unsettled"]), "{name}");
        assert_eq!(v["rows"], json!([]));
    }
}

#[test]
fn ac_sweep_esr_buck_counts_both_sides_of_the_resonance() {
    let folder = TestDirectory::new("esr-phase");
    let d = json!({"version":36,"simulation":{"timeStep_s":2e-8,"stopTime_s":0.012},
    "parts":{
        "V1":{"type":"dc","parameters":{"voltage_V":12.0}},
        "Q1":{"type":"nmos","parameters":{}},
        "D1":{"type":"diode","parameters":{}},
        "L1":{"type":"inductor","parameters":{"inductance_H":1e-05,"initialCurrent_A":5.0},"record":{"current":true}},
        "C1":{"type":"capacitor","parameters":{"capacitance_F":0.001,"initialVoltage_V":5.0,"esr_ohm":0.015},"record":{"voltage":true}},
        "R1":{"type":"resistor","parameters":{"resistance_ohm":1.0}},
        "GND":{"type":"ground","parameters":{}},
        "VO":{"type":"voltmeter","parameters":{}},
        "K":{"type":"carrier","parameters":{"frequency_Hz":300000.0,"phase_deg":0.0,"amplitude_pp":1.0,"offset":0.5,"waveform":1.0}},
        "M":{"type":"comparator","parameters":{}},
        "VS":{"type":"voltageSensor","parameters":{"gain":1.0}},
        "REF":{"type":"constant","parameters":{"value":5.0}},
        "ERR":{"type":"sum","parameters":{"inputs":"|+-","iconShape":"round"}},
        "PI":{"type":"pi","parameters":{"kp":4.0,"ki":40212.385965949354,"initialIntegral":0.4166666666666667,"min":0,"max":0.95}}
    },"nets":{
        "in":["V1.p","Q1.d"],
        "sw":["Q1.s","D1.k","L1.p"],
        "out":["L1.n","C1.p","R1.p","VO.p","VS.p"],
        "g":["V1.n","D1.a","C1.n","R1.n","VO.n","GND.ref","VS.n"],
        "duty":["PI.out","M.plus"],
        "gate":["M.out","Q1.g"],
        "vs":["VS.out","ERR.in2"],
        "ref":["REF.out","ERR.in1"],
        "e":["ERR.out","PI.in"],
        "k":["K.out","M.minus"]
    }});
    let v = boost_sweep_case(
        &folder,
        d,
        &[
            "--block",
            "PI",
            "--points",
            "21",
            "--from-hz",
            "200",
            "--to-hz",
            "30000",
        ],
    );
    let s = &v["summary"];
    assert_eq!(s["gainMarginStatus"], "confirmed");
    assert_eq!(s["gainMarginForDecrease"], true);
    assert!((s["gainMargin_dB"].as_f64().unwrap() - 24.2).abs() < 0.2);
    assert!((s["phaseCrossover_Hz"].as_f64().unwrap() - 3287.).abs() < 10.);
    assert!((s["phaseMargin_deg"].as_f64().unwrap() - 47.8).abs() < 0.5);
    let list = folder.run(
        &[
            "tuning-candidates",
            "boost.litzsim",
            "--sweep",
            v["sweepId"].as_str().unwrap(),
            "--expect",
            v["baseRevision"].as_str().unwrap(),
        ],
        true,
    );
    assert_eq!(list.get("measuredWarning"), Some(&Value::Null));
}

#[test]
fn ac_sweep_second_clock_snubber_is_not_a_periodic_load() {
    let folder = TestDirectory::new("second-rail");
    let mut d = ac_boost();
    // 32.5 cycles of the second rail per half-millisecond startup bin.
    let rail = json!({
        "XP":{"type":"pwm","parameters":{"frequency_Hz":65000,"duty":0.25}},
        "XQ":{"type":"nmos","parameters":{}},
        "XD":{"type":"diode","parameters":{}},
        "XL":{"type":"inductor","parameters":{"inductance_H":0.0001,"initialCurrent_A":0}},
        "XC":{"type":"capacitor","parameters":{"capacitance_F":0.0001,"initialVoltage_V":0,"esr_ohm":0.01}},
        "XR":{"type":"resistor","parameters":{"resistance_ohm":2}},
        "RS":{"type":"resistor","parameters":{"resistance_ohm":10}},
        "CS":{"type":"capacitor","parameters":{"capacitance_F":1e-9,"initialVoltage_V":0}}
    });
    d["parts"]
        .as_object_mut()
        .unwrap()
        .extend(rail.as_object().unwrap().clone());
    let n = &mut d["nets"];
    n["in"].as_array_mut().unwrap().push(json!("XQ.d"));
    n["g"]
        .as_array_mut()
        .unwrap()
        .extend(["XD.a", "XC.n", "XR.n", "CS.n"].map(Value::from));
    n["xg"] = json!(["XP.out", "XQ.g"]);
    n["xs"] = json!(["XQ.s", "XD.k", "XL.p", "RS.p"]);
    n["xo"] = json!(["XL.n", "XC.p", "XR.p"]);
    n["snub"] = json!(["RS.n", "CS.p"]);
    let result = boost_sweep_case(
        &folder,
        d,
        &[
            "--net",
            "duty",
            "--output",
            "VC_V",
            "--from-hz",
            "1000",
            "--to-hz",
            "1000",
        ],
    );
    assert_eq!(result["state"], "completed");
    assert!(result["operating"]["period_s"].is_null());
    assert_eq!(result["rows"][0]["reasons"], json!([]));
}

#[test]
fn ac_sweep_never_mixes_the_two_levels_of_a_slow_load() {
    let folder = TestDirectory::new("slow-pulses");
    let mut d: Value =
        serde_json::from_str(include_str!("../../../examples/digital-pwm-buck.litzsim")).unwrap();
    for hz in [25, 50] {
        d["parts"]["LOAD"]["parameters"]["frequency_Hz"] = json!(hz);
        std::fs::write(folder.0.join("slow.litzsim"), d.to_string()).unwrap();
        let v = folder.run(
            &[
                "ac-sweep",
                "slow.litzsim",
                "--block",
                "PI_V",
                "--points",
                "11",
                "--measure-periodic",
            ],
            true,
        );
        assert_eq!(v["state"], "blocked");
        assert_eq!(v["reasons"], json!(["periodic"]));
        assert_eq!(v["operating"]["period_s"], 1. / hz as f64);
        assert_eq!(v["operating"]["periodicAvailable"], false);
        assert_eq!(v["operating"]["loads"][0]["values"], json!([5., 2.5]));
        assert_eq!(v["rows"], json!([]));
        assert_eq!(v["crossings"], json!([]));
        assert_eq!(v["summary"]["phaseMarginStatus"], "unchecked");
    }
}

#[test]
fn ac_sweep_load_change_cannot_split_the_curve() {
    let folder = TestDirectory::new("late-load");
    let mut d: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    d["simulation"]["stopTime_s"] = json!(0.04);
    for at in [0.03, 0.05] {
        d["parts"]["LOAD"]["parameters"]["stepTime_s"] = json!(at);
        std::fs::write(folder.0.join("buck.litzsim"), d.to_string()).unwrap();
        let v = folder.run(
            &[
                "ac-sweep",
                "buck.litzsim",
                "--block",
                "PI_V",
                "--from-hz",
                "100",
                "--to-hz",
                "1000",
                "--points",
                "2",
            ],
            true,
        );
        if at < 0.04 {
            assert!(v["operating"]["to_s"].as_f64().unwrap() >= 0.04);
            for (r, g) in v["rows"].as_array().unwrap().iter().zip([26.44, 4.26]) {
                assert!((r["gain_dB"].as_f64().unwrap() - g).abs() < 0.2);
            }
        } else {
            assert_eq!(v["error"]["code"], "operatingPointChange");
            assert_eq!(v["error"]["targetId"], "LOAD");
            assert_eq!(v["error"]["actual"], at);
        }
    }
}

#[test]
fn ac_sweep_distinguishes_zero_bias_and_an_unexcited_reference() {
    let folder = TestDirectory::new("ac-zero");
    let mut d = ac_boost();
    d["parts"]["ZERO"] = json!({"type":"constant","parameters":{"value":0}});
    d["parts"]["INJ"] = json!({"type":"acInjection","parameters":{}});
    d["parts"]["ADD"] = json!({"type":"sum","parameters":{"inputs":"|++","iconShape":"round"}});
    d["nets"]["x"] = json!(["ZERO.out", "INJ.in"]);
    d["nets"]["a"] = json!(["INJ.out", "ADD.in1"]);
    d["nets"]["b"] = json!(["CMD.out", "ADD.in2"]);
    d["nets"]["duty"] = json!(["ADD.out", "PWM.duty"]);
    let args = &[
        "--inject",
        "INJ",
        "--output",
        "VC_V",
        "--from-hz",
        "1000",
        "--to-hz",
        "1000",
    ][..];
    let v = boost_sweep_case(&folder, d.clone(), args);
    assert_eq!(v["error"]["code"], "peakRequired");
    assert_eq!(v["error"]["path"], "/settings/peak");
    let v = boost_sweep_case(
        &folder,
        d,
        &[args, &["--peak", "0.001", "--input", "CMD_out"]].concat(),
    );
    assert_eq!(v["rows"][0]["error"]["code"], "weakReference");
    assert_eq!(v["rows"][0]["error"]["path"], "/settings/input");
    assert!(v["rows"][0]["gain_dB"].is_null());
}

#[test]
fn ac_sweep_observes_full_line_periods() {
    let folder = TestDirectory::new("line-period");
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../examples/pfc-stage.litzsim")).unwrap();
    for hz in [50., 60.] {
        doc["parts"]["Vac"]["parameters"]["frequency_Hz"] = json!(hz);
        std::fs::write(folder.0.join("line.litzsim"), doc.to_string()).unwrap();
        let v = folder.run(
            &[
                "ac-sweep",
                "line.litzsim",
                "--pin",
                "X2/CS1.out",
                "--from-hz",
                "1000",
                "--to-hz",
                "1000",
                "--jobs",
                "3",
                "--measure-periodic",
            ],
            true,
        );
        assert_eq!(v["state"], "completed");
        assert_eq!(v["reasons"], json!(["periodic"]));
        assert!((v["operating"]["period_s"].as_f64().unwrap() * hz - 1.).abs() < 1e-9);
        let row = &v["rows"][0];
        assert_eq!(row["status"], "completed");
        let n = row["window_s"].as_f64().unwrap() * hz;
        assert!(n >= 0.999999 && (n - n.round()).abs() < 1e-9);
    }
}

#[test]
fn ac_sweep_checks_unrecorded_limits() {
    use std::fs;
    let folder = TestDirectory::new("ac-peak");
    let mut buck: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    buck["parts"]["VS"]["parameters"]["gain"] = json!(0.);
    buck["parts"]["PI"]
        .as_object_mut()
        .unwrap()
        .remove("record");
    buck["simulation"] = json!({"timeStep_s":5e-6,"stopTime_s":0.001});
    fs::write(folder.0.join("buck.litzsim"), buck.to_string()).unwrap();
    let args = [
        "ac-sweep",
        "buck.litzsim",
        "--inject",
        "INJ",
        "--to-hz",
        "1000",
        "--from-hz",
        "1000",
    ];
    for flags in [&["--loop"][..], &["--peak", "0.05", "--output", "VC_V"]][..].iter() {
        let result = folder.run(&[&args[..], flags].concat(), true);
        assert_eq!(result["state"], "blocked", "{result}");
        assert!(
            result["reasons"]
                .as_array()
                .unwrap()
                .contains(&json!("limit"))
        );
        let hit = &result["limits"][0];
        assert_eq!(hit["blockId"], "PI");
        assert!(hit["output"] == hit["min"] || hit["output"] == hit["max"]);
        assert_eq!(result["rows"], json!([]));
        assert!(
            (1..=600).contains(
                &result["event"]["trace"]["samples"]
                    .as_array()
                    .unwrap()
                    .len()
            )
        );
    }

    // Even one saved sample per tone period must not thin the sweep.
    buck["parts"]["VS"]["parameters"]["gain"] = json!(1.);
    buck["simulation"]["outputStep_s"] = json!(0.001);
    fs::write(folder.0.join("buck.litzsim"), buck.to_string()).unwrap();
    let sparse = folder.run(
        &[&args[..], &["--peak", "0.05", "--output", "VC_V"]].concat(),
        true,
    );
    assert_eq!(sparse["rows"][0]["warnings"], json!([]));

    // The sampler still misses the perturbation near its Nyquist limit.
    let weak = folder.run(
        &[
            "ac-sweep",
            "buck.litzsim",
            "--inject",
            "INJ",
            "--loop",
            "--from-hz",
            "4999.99",
            "--to-hz",
            "4999.99",
            "--peak",
            "0.05",
        ],
        true,
    );
    assert_eq!(weak["rows"][0]["warnings"], json!(["aboveRecommendedBand"]));
    assert_eq!(weak["rows"][0]["status"], "failed");
    assert_eq!(weak["rows"][0]["error"]["code"], "noResponse");
    assert!(weak["rows"][0]["gain_dB"].is_null());
}

#[test]
fn batch_keeps_measurements_but_clears_pruned_paths_between_lists() {
    use std::fs;
    let folder = TestDirectory::new("batch-retention");
    fs::write(
        folder.0.join("rc.litzsim"),
        include_bytes!("../../../examples/rc.litzsim"),
    )
    .unwrap();
    let run = |voltages: std::ops::RangeInclusive<i32>| {
        let cases: Vec<_> = voltages
            .map(|v| json!({"caseId":format!("V{v}"),"values":{"V":v}}))
            .collect();
        let list = json!({
            "version":1, "targets":{"V":{"op":"setParameter","id":"V1","key":"voltage_V"}},
            "cases":cases,
            "measures":[
                {"id":"avg","channel":"VC_V","stat":"average","from_s":0,"to_s":0.005},
                {"id":"min","channel":"VC_V","stat":"minimum","from_s":0,"to_s":0.005},
                {"id":"max","channel":"VC_V","stat":"maximum","from_s":0,"to_s":0.005},
                {"id":"pp","channel":"VC_V","stat":"ripple","from_s":0,"to_s":0.005}
            ]
        });
        fs::write(folder.0.join("cases.json"), list.to_string()).unwrap();
        folder.run(&["batch", "rc.litzsim", "--cases", "cases.json"], true)
    };
    let first = run(4..=15);
    let rows = first["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 12);
    let mut ids = std::collections::HashSet::new();
    for (i, row) in rows.iter().enumerate() {
        assert!(ids.insert(row["runId"].as_str().unwrap()));
        assert_eq!(row["caseId"], format!("V{}", i + 4));
        assert_eq!(row["status"], "completed");
        assert!(row["measures"]["avg"].is_number());
        if i < 2 {
            assert!(row["runDirectory"].is_null());
            assert_eq!(row["runDirectoryReason"], "pruned");
        }
    }
    let old = &rows[0];
    assert_eq!(old["caseId"], "V4");
    assert_eq!(old["status"], "completed");
    assert!(old["measures"]["avg"].is_number());
    let m = &old["measures"];
    assert_eq!(
        m["pp"],
        m["max"].as_f64().unwrap() - m["min"].as_f64().unwrap()
    );
    assert!(
        rows[2..]
            .iter()
            .all(|row| Path::new(row["runDirectory"].as_str().unwrap()).is_dir())
    );
    let second = run(25..=25);
    let new = &second["rows"][0];
    assert!(rows.iter().all(|r| r["runId"] != new["runId"]));
    let root = folder.0.join("runs/rc");
    assert!(!root.join(old["runId"].as_str().unwrap()).exists());
    assert!(!Path::new(rows[2]["runDirectory"].as_str().unwrap()).exists());
    assert!(old["runDirectory"].is_null());
    assert_eq!(old["runDirectoryReason"], "pruned");
    let path = Path::new(new["runDirectory"].as_str().unwrap());
    let record: Value = serde_json::from_slice(&fs::read(path.join("case.json")).unwrap()).unwrap();
    assert_eq!(record["caseId"], "V25");
    assert!(path.join("result.litzwave").is_file());
}

#[test]
fn batch_validates_the_final_simulation_grid() {
    use std::fs;
    let folder = TestDirectory::new("batch-grid");
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/rc.litzsim")).unwrap();
    let mut list = json!({
        "version":1, "targets":{"V":{"op":"setParameter","id":"V1","key":"voltage_V"}},
        "cases":[{"caseId":"low","values":{"V":4}},{"caseId":"base","values":{"V":5}},{"caseId":"high","values":{"V":6}}],
        "measures":[{"id":"avg","channel":"VC_V","stat":"average","from_s":0,"to_s":0.005}]
    });
    let run = |source: &Value, list: &Value, ok| {
        fs::write(folder.0.join("rc.litzsim"), source.to_string()).unwrap();
        fs::write(folder.0.join("cases.json"), list.to_string()).unwrap();
        folder.run(&["batch", "rc.litzsim", "--cases", "cases.json"], ok)
    };
    let mut base = source.clone();
    base["variables"] = json!({"n":4});
    base["simulation"]["timeStep_s"] = json!(" n * 1u ");
    base["simulation"]["outputStep_s"] = json!("n * 5u");
    let varying = json!({
        "version":1, "targets":{"V":{"op":"setVariable","name":"n"}},
        "cases":list["cases"], "measures":list["measures"]
    });
    let intervals = run(&base, &varying, true);
    assert_eq!(intervals["rows"].as_array().unwrap().len(), 3);
    for (row, n) in intervals["rows"]
        .as_array()
        .unwrap()
        .iter()
        .zip([4., 5., 6.])
    {
        assert_eq!(
            row["resolvedSimulation"],
            json!({"timeStep_s":n*1e-6,"outputStep_s":n*5e-6})
        );
        let path = Path::new(row["runDirectory"].as_str().unwrap());
        let status: Value =
            serde_json::from_slice(&fs::read(path.join("status.json")).unwrap()).unwrap();
        assert_eq!(status["timeStepFormula"], " n * 1u ");
    }

    for explicit in [false, true] {
        if explicit {
            source["simulation"]["outputStep_s"] = json!(20e-6);
        }
        for (step, output) in [(1e-6, 5e-6), (15e-6, 45e-6)] {
            list["simulation"] = json!({"timeStep_s":step,"outputStep_s":output});
            let table = run(&source, &list, true);
            let rows = table["rows"].as_array().unwrap();
            assert_eq!(rows.len(), 3);
            for row in rows {
                assert_eq!(row["status"], "completed");
                let path = Path::new(row["runDirectory"].as_str().unwrap());
                let snapshot: Value =
                    serde_json::from_slice(&fs::read(path.join("circuit.litzsim")).unwrap())
                        .unwrap();
                assert_eq!(snapshot["simulation"]["timeStep_s"], step);
                assert_eq!(snapshot["simulation"]["outputStep_s"], output);
                assert_eq!(
                    snapshot["parts"]["V1"]["parameters"]["voltage_V"],
                    row["requested"]["V"]
                );
            }
        }
    }
    list["simulation"]["timeStep_s"] = json!(10e-6);
    let rejected = run(&source, &list, false);
    for row in rejected["rows"].as_array().unwrap() {
        assert_eq!(row["stage"], "candidate");
        assert_eq!(row["error"]["targetId"], "outputStep_s");
        assert!(row["runId"].is_null());
    }

    // Tick 11 rounds just above the requested measurement start.
    let mut rounded = source.clone();
    rounded["simulation"] = json!({
        "timeStep_s": 1.1e-6, "outputStep_s": 1.1e-6,
        "outputStart_s": 12.1e-6, "stopTime_s": 22e-6
    });
    let mut window = list.clone();
    window["simulation"] = json!({});
    window["cases"].as_array_mut().unwrap().truncate(1);
    window["measures"][0]["from_s"] = json!(12.1e-6);
    window["measures"][0]["to_s"] = json!(22e-6);
    let table = run(&rounded, &window, true);
    assert!(table["rows"][0]["measures"]["avg"].is_number());

    // Even a constant-valued s-expression must not be overwritten by a numeric case.
    source["variables"] = json!({"F":"s^0"});
    list["targets"]["V"] = json!({"op":"setVariable","name":"F"});
    list["simulation"] = json!({});
    let refused = run(&source, &list, false);
    for row in refused["rows"].as_array().unwrap() {
        assert_eq!(row["stage"], "candidate");
        assert_eq!(row["error"]["path"], "/variables/F");
        assert!(row["runId"].is_null());
    }

    // Branch on an integration tick between output samples, with no control
    // graph. Even a no-op variable edit must check indirect non-resistor uses.
    source["variables"] = json!({"load":1000, "alias":"load"});
    source["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("alias");
    list["targets"]["V"] = json!({"op":"setVariable","name":"load"});
    list["cases"] = json!([{"caseId":"a","values":{"V":500}}]);
    list["simulation"] = json!({"timeStep_s":1e-6,"outputStep_s":5e-6});
    for invalid in [0., 0.0010005, 0.005] {
        list["commonUntil_s"] = json!(invalid);
        assert_eq!(
            run(&source, &list, false)["error"]["code"],
            "invalidRequest"
        );
    }
    list["commonUntil_s"] = json!(0.001001);
    let changed = run(&source, &list, true);
    list["cases"][0]["values"]["V"] = json!(1000);
    let base = run(&source, &list, true);
    assert!(
        changed["rows"][0]["measures"]["avg"].as_f64().unwrap()
            > base["rows"][0]["measures"]["avg"].as_f64().unwrap()
    );
    source["parts"]["V1"]["parameters"]["voltage_V"] = json!("alias / 200");
    assert_eq!(
        run(&source, &list, false)["error"]["code"],
        "invalidRequest"
    );

    // A sampler stores both numeric targets inside one clock. Report each applied scalar.
    let mut buck: Value =
        serde_json::from_str(include_str!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    buck["parts"]["ZOH_V"]["parameters"]["soc"] =
        json!({"mode":"fixed","frequency_Hz":"fsw","phase_deg":0});
    let clocks = json!({
        "version":1, "simulation":{"stopTime_s":0.0005},
        "targets":{
            "f":{"op":"setParameter","id":"ZOH_V","key":"soc.frequency_Hz"},
            "p":{"op":"setParameter","id":"ZOH_V","key":"soc.phase_deg"}
        },
        "cases":[{"caseId":"clock","values":{"f":20000,"p":90}}],
        "measures":[{"id":"avg","channel":"VC_V","stat":"average","from_s":0,"to_s":0.0005}]
    });
    let table = run(&buck, &clocks, true);
    assert_eq!(table["rows"][0]["applied"], json!({"f":20000.0,"p":90.0}));
}

#[test]
fn batch_branch_keeps_the_sine_capacitor_current_with_or_without_a_meter() {
    let folder = TestDirectory::new("branch-current");
    let mut source = json!({"version":33,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":10e-6},
        "parts":{"G":{"type":"ground","parameters":{}},
        "V":{"type":"sine","parameters":{"frequency_Hz":1000,"amplitude_V":10},"record":{"current":true}},
        "C":{"type":"capacitor","parameters":{"initialVoltage_V":0,"capacitance_F":1e-6,"esr_ohm":0},"record":{"current":true}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":100}}},
        "nets":{"bus":["V.p","C.p","R.p"],"ground":["G.ref","V.n","C.n","R.n"]}});
    let cases = json!({"version":1,"commonUntil_s":2e-6,
        "targets":{"r":{"op":"setParameter","id":"R","key":"resistance_ohm"}},
        "cases":[{"caseId":"step","values":{"r":50}}],
        "measures":[{"id":"i","channel":"C_A","stat":"average","from_s":2e-6,"to_s":10e-6}]});
    std::fs::write(folder.0.join("cases.json"), cases.to_string()).unwrap();
    // A directly connected series pair stays pinned as a block. Replacing
    // only the chord current would break KCL at the floating midpoint.
    let mut series = source.clone();
    series["parts"]["C2"] = source["parts"]["C"].clone();
    series["parts"]["C2"]["parameters"]["capacitance_F"] = json!(2e-6);
    series["nets"]["mid"] = json!(["C.n", "C2.p"]);
    series["nets"]["ground"] = json!(["G.ref", "V.n", "C2.n", "R.n"]);
    std::fs::write(folder.0.join("series.litzsim"), series.to_string()).unwrap();
    let result = folder.run(&["batch", "series.litzsim", "--cases", "cases.json"], true);
    let dir = result["rows"][0]["runDirectory"].as_str().unwrap();
    assert!(!Path::new(dir).join("end-state.json").exists());
    assert_eq!(
        folder.run(&["apply-end-state", "series.litzsim", dir], false)["error"]["reason"],
        "runKind"
    );
    let wave = litzsim_core::waves::read(&Path::new(dir).join("result.litzwave")).unwrap();
    let mut pair = wave.rows().filter(|r| r[0] == 2e-6);
    let left = pair.next().unwrap();
    let right = pair.next().unwrap();
    let [a, b] =
        ["C_A", "C2_A"].map(|name| wave.channels().iter().position(|c| c.name == name).unwrap());
    assert_eq!(left[b], right[b]);
    assert!((right[a] - right[b]).abs() < 1e-9);
    for meter in [false, true] {
        if meter {
            source["parts"]["AM"] = json!({"type":"ammeter","parameters":{}});
            source["nets"]["source"] = json!(["V.p", "AM.p"]);
            source["nets"]["bus"] = json!(["AM.n", "C.p", "R.p"]);
        }
        std::fs::write(folder.0.join("source.litzsim"), source.to_string()).unwrap();
        let result = folder.run(&["batch", "source.litzsim", "--cases", "cases.json"], true);
        let dir = result["rows"][0]["runDirectory"].as_str().unwrap();
        let wave = litzsim_core::waves::read(&Path::new(dir).join("result.litzwave")).unwrap();
        let mut pair = wave.rows().filter(|r| r[0] == 2e-6);
        let right = pair.nth(1).unwrap();
        let current = |name| right[wave.channels().iter().position(|c| c.name == name).unwrap()];
        let omega = std::f64::consts::TAU * 1000.;
        let phase = omega * right[0];
        let cap = 1e-6 * 10. * omega * phase.cos();
        let input = cap + 10. * phase.sin() / 50.;
        assert!((current("C_A") - cap).abs() < 1e-9);
        assert!((current("V_A") + input).abs() < 1e-9);
        if meter {
            assert!((current("AM_A") - input).abs() < 1e-9);
        }
    }
}

#[test]
fn batch_branch_replays_the_pwm_boundary_against_a_single_load_step() {
    use std::fs;
    let folder = TestDirectory::new("batch-branch");
    let mut source: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    source["simulation"]["stopTime_s"] = json!(0.0012);
    source["parts"]["LOAD"]["parameters"]["stepTime_s"] = json!(0.001);
    source["parts"]["VR1"]["record"] = json!({"current":true});
    let values = [1.5, 2.5];
    let mut cases = Vec::new();
    for (i, value) in values.iter().enumerate() {
        source["parts"]["LOAD"]["parameters"]["after"] = json!(value);
        fs::write(folder.0.join("step.litzsim"), source.to_string()).unwrap();
        folder.run(&["run", "step.litzsim", &format!("{i}.litzwave")], true);
        cases.push(json!({"caseId": i.to_string(), "values":{"r":value}}));
    }
    source["parts"].as_object_mut().unwrap().remove("LOAD");
    source["layout"].as_object_mut().unwrap().remove("LOAD");
    source["nets"]
        .as_object_mut()
        .unwrap()
        .retain(|_, pins| !pins.as_array().unwrap().iter().any(|pin| pin == "VR1.r"));
    source["parts"]["VR1"]["type"] = json!("resistor");
    source["parts"]["VR1"]["parameters"] = json!({"resistance_ohm":2.5});
    fs::write(folder.0.join("buck.litzsim"), source.to_string()).unwrap();
    let started = folder.run(&["start", "buck.litzsim"], true);
    let dir = started["runDirectory"].as_str().unwrap();
    let status = terminal(&folder, dir, "completed");
    let disk: Value =
        serde_json::from_slice(&fs::read(Path::new(dir).join("status.json")).unwrap()).unwrap();
    assert_eq!(status["build"]["version"], litzsim_core::VERSION);
    assert_eq!(status["build"]["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(disk["build"], status["build"]);
    assert_eq!(
        folder.run(&["runs", "buck.litzsim"], true)["runs"][0]["build"],
        status["build"]
    );
    let list = json!({
        "version":1, "commonUntil_s":0.001,
        "targets":{"r":{"op":"setParameter","id":"VR1","key":"resistance_ohm"}},
        "cases":cases,
        "measures":[{"id":"i","channel":"VR1_A","stat":"average","from_s":0.001,"to_s":0.0012}]
    });
    fs::write(folder.0.join("cases.json"), list.to_string()).unwrap();
    let table = folder.run(
        &[
            "batch",
            "buck.litzsim",
            "--cases",
            "cases.json",
            "--jobs",
            "2",
        ],
        true,
    );
    for i in 0..values.len() {
        let row = &table["rows"][i];
        let path = Path::new(row["runDirectory"].as_str().unwrap());
        let expected = fs::read(folder.0.join(format!("{i}.litzwave"))).unwrap();
        let wave = fs::read(path.join("result.litzwave")).unwrap();
        assert!(
            wave == expected,
            "changed samples or edge order for case {i}"
        );
        let case: Value =
            serde_json::from_slice(&fs::read(path.join("case.json")).unwrap()).unwrap();
        assert_eq!(case["before"]["r"], 2.5);
        assert_eq!(case["build"], status["build"]);
        assert_eq!(case["replay"]["cases"], json!([cases[i]]));
        fs::write(folder.0.join("one.json"), case["replay"].to_string()).unwrap();
        let replay = folder.run(
            &[
                "batch",
                path.join("base.litzsim").to_str().unwrap(),
                "--cases",
                "one.json",
                "--expect",
                case["baseRevision"].as_str().unwrap(),
            ],
            true,
        );
        let rerun = Path::new(replay["rows"][0]["runDirectory"].as_str().unwrap());
        assert!(fs::read(rerun.join("result.litzwave")).unwrap() == wave);
    }
}
#[test]
fn batch_preserves_case_identity_across_scopes_and_partial_failure() {
    use std::fs;
    let folder = TestDirectory::new("batch");
    let file = "nested.litzsim";
    let source = include_bytes!("../../litzsim-core/tests/subcircuits/nested.litzsim");
    fs::write(folder.0.join(file), source).unwrap();
    let inspected = folder.run(&["inspect", file, "--json", "--only", "revision"], true);
    let revision = inspected["revision"].as_str().unwrap();
    let list = json!({
        "version":1, "simulation":{"stopTime_s":0.0005},
        "targets":{
            "k":{"op":"setVariable","name":"k_total"},
            "a":{"op":"setParameter","in":"Drive","id":"S1","key":"k"},
            "r":{"op":"setParameter","id":"R1","key":"resistance_ohm"}
        },
        "cases":[
            {"caseId":"base","values":{"k":2,"a":3,"r":10}},
            {"caseId":"short","values":{"k":2,"a":3,"r":0}},
            {"caseId":"hi","values":{"k":3,"a":3,"r":10}},
            {"caseId":"load","values":{"k":2,"a":3,"r":20}},
            {"caseId":"lo","values":{"k":1,"a":3,"r":10}}
        ],
        "measures":[{"id":"y","channel":"X1/S2/G1_out","stat":"average","from_s":0.0002,"to_s":0.0005}],
        "slopes":[
            {"measure":"y","axis":"r","center":"base","minus":"short","plus":"load"},
            {"measure":"y","axis":"k","center":"base","minus":"lo","plus":"hi"}
        ]
    });
    let run = |cases: &Value, rev: &str| {
        fs::write(folder.0.join("cases.json"), cases.to_string()).unwrap();
        folder.run(
            &["batch", file, "--cases", "cases.json", "--expect", rev],
            false,
        )
    };
    assert_eq!(run(&list, "stale")["error"]["code"], "revisionConflict");
    for (path, replacement) in [
        ("/version", json!(2)),
        ("/targets/k", list["targets"]["r"].clone()),
        ("/cases/4/caseId", json!("hi")),
        ("/cases/4/values", json!({"k":1,"a":3})),
        ("/cases/4/values/k", json!(0)),
        ("/cases/4/values/r", json!(9)),
        ("/slopes/1/plus", json!("missing")),
    ] {
        let mut invalid = list.clone();
        *invalid.pointer_mut(path).unwrap() = replacement;
        assert_eq!(
            run(&invalid, revision)["error"]["code"],
            "invalidRequest",
            "{path}"
        );
    }
    assert!(!folder.0.join("runs").exists());
    let response = run(&list, revision);
    let serial = folder.run(
        &[
            "batch",
            file,
            "--cases",
            "cases.json",
            "--jobs",
            "1",
            "--expect",
            revision,
        ],
        false,
    );
    let invalid = folder.run(
        &["batch", file, "--cases", "cases.json", "--jobs", "0"],
        false,
    );
    assert_eq!(invalid["error"]["code"], "invalidRequest");
    let rows = response["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    let current = folder.run(&["runs", file, "--current"], true);
    let simulation_revision = &current["simulationRevision"];
    let listed = folder.run(&["runs", file], true);
    for run in listed["runs"].as_array().unwrap() {
        let base = &run["case"]["baseSimulationRevision"];
        assert!(base == simulation_revision && run["simulationRevision"] != *base);
    }
    for (i, (row, case)) in rows
        .iter()
        .zip(list["cases"].as_array().unwrap())
        .enumerate()
    {
        let other = &serial["rows"][i];
        for key in [
            "caseId", "applied", "status", "stage", "error", "measures", "slopes",
        ] {
            assert_eq!(row[key], other[key], "{key}");
        }
        if let Some(path) = row["runDirectory"].as_str() {
            for name in ["case.json", "circuit.litzsim", "result.litzwave"] {
                let bytes = |dir: &str| fs::read(Path::new(dir).join(name)).unwrap();
                assert!(
                    bytes(path) == bytes(other["runDirectory"].as_str().unwrap()),
                    "{name}"
                );
            }
        }
        assert_eq!(row["caseId"], case["caseId"]);
        if row["caseId"] == "short" {
            assert_eq!(row["stage"], "candidate");
            assert!(row["runId"].is_null() && row["runDirectory"].is_null());
            continue;
        }
        assert_eq!(row["status"], "completed", "{row}");
        // STEP1 -> S1 (3) -> S2 (2*k_total) throughout the interval.
        let expected = 6.0 * case["values"]["k"].as_f64().unwrap();
        assert!((row["measures"]["y"].as_f64().unwrap() - expected).abs() < 1e-10);
        let dir = Path::new(row["runDirectory"].as_str().unwrap());
        let read =
            |name| serde_json::from_slice::<Value>(&fs::read(dir.join(name)).unwrap()).unwrap();
        let record = read("case.json");
        assert_eq!(record["baseRevision"], revision);
        assert_eq!(record["caseId"], row["caseId"]);
        assert_eq!(record["applied"], row["requested"]);
        assert_eq!(record["caseCount"], 5);
        assert_eq!(&record["baseSimulationRevision"], simulation_revision);
        assert_eq!(
            record["resolvedParameters"]["X1/S2/G1"]["gain"],
            expected / 3.0
        );
        assert!(
            record["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["in"] == "Drive")
        );
        let snapshot = read("circuit.litzsim");
        assert_eq!(snapshot["simulation"]["stopTime_s"], 0.0005);
        assert_eq!(
            snapshot["parts"]["R1"]["parameters"]["resistance_ohm"],
            row["applied"]["r"]
        );
        let status = read("status.json");
        assert_eq!(status["runId"], row["runId"]);
        assert_ne!(status["revision"], revision);
        assert_eq!(
            status["revision"],
            folder.run(
                &[
                    "inspect",
                    dir.join("circuit.litzsim").to_str().unwrap(),
                    "--json",
                    "--only",
                    "revision"
                ],
                true
            )["revision"]
        );
    }
    let slopes = &rows[0]["slopes"];
    assert!(slopes[0]["value"].is_null());
    assert!(slopes[0]["reason"].as_str().unwrap().contains("short"));
    assert!((slopes[1]["value"].as_f64().unwrap() - 6.0).abs() < 1e-10);

    let mut partial = list;
    partial["measures"][0]["to_s"] = json!(0.0006);
    partial["slopes"].as_array_mut().unwrap().remove(0);
    partial["cases"]
        .as_array_mut()
        .unwrap()
        .retain(|c| c["values"]["r"] == 10);
    let result = run(&partial, revision);
    let center = &result["rows"][0];
    assert_eq!(center["stage"], "measurement");
    assert_eq!(center["error"]["code"], "incompleteInterval");
    assert!(center["slopes"][0]["value"].is_null());
    assert!(center["slopes"][0]["reason"].is_string());
    assert_eq!(fs::read(folder.0.join(file)).unwrap(), source);
}

#[test]
fn variable_run_snapshot_reproduces_numeric_waveform_after_source_changes() {
    use std::fs;
    let folder = TestDirectory::new("variables-snapshot");
    let mut numeric: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    numeric["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(0.125);
    numeric["parts"]["REF"] = json!({"type":"constant","parameters":{"value":2}});
    numeric["parts"]["TF"] = json!({
        "type":"transferFunction", "record":{"output":true},
        "parameters":{"numerator":[2000],"denominator":[1,1000],"initialState":[0.25]}
    });
    numeric["parts"]["PROBE"] = json!({"type":"voltageProbe","parameters":{}});
    numeric["nets"]["reference"] = json!(["REF.out", "TF.in"]);
    numeric["nets"]["signal"] = json!(["TF.out", "PROBE.p"]);
    let mut source = numeric.clone();
    source["variables"] = json!({"f_c":"1k", "twice":"2*f_c", "esr":"1u"});
    source["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("f_c");
    source["parts"]["C1"]["parameters"]["esr_ohm"] = json!("esr");
    source["parts"]["TF"]["parameters"] =
        json!({"expression":"twice/(s+f_c)","initialState":[0.25]});
    let file = "formulas.litzsim";
    let path = folder.0.join(file);
    fs::write(folder.0.join("numeric.litzsim"), numeric.to_string()).unwrap();
    fs::write(&path, source.to_string()).unwrap();

    let fixed = folder.run(&["run", "numeric.litzsim", "numeric.litzwave"], true);
    let formula = folder.run(&["run", file, "formula.litzwave"], true);
    let rows = fs::read(folder.0.join("numeric.litzwave")).unwrap();
    assert_eq!(fs::read(folder.0.join("formula.litzwave")).unwrap(), rows);
    assert_eq!(fixed["integrationStep"], formula["integrationStep"]);
    assert_eq!(fixed["warnings"], formula["warnings"]);

    let inspected = folder.run(&["inspect", file, "--json"], true);
    let layout = folder.run(&["layout", file, "--json"], true);
    assert_eq!(layout["revision"], inspected["revision"]);
    let started = folder.run(&["start", file], true);
    let run = started["runDirectory"].as_str().unwrap();
    let status = terminal(&folder, run, "completed");
    assert_eq!(status["revision"], inspected["revision"]);
    let run_path = PathBuf::from(run);
    assert_eq!(fs::read(run_path.join("result.litzwave")).unwrap(), rows);
    let snapshot = run_path.join("circuit.litzsim");
    let stored: Value = serde_json::from_slice(&fs::read(&snapshot).unwrap()).unwrap();
    assert_eq!(stored["variables"], source["variables"]);
    assert_eq!(
        stored["parts"]["TF"]["parameters"],
        source["parts"]["TF"]["parameters"]
    );
    assert_eq!(stored["parts"]["C1"]["parameters"]["esr_ohm"], "esr");

    source["variables"]["f_c"] = json!("2k");
    fs::write(&path, source.to_string()).unwrap();
    folder.run(&["run", file, "updated.litzwave"], true);
    assert_ne!(fs::read(folder.0.join("updated.litzwave")).unwrap(), rows);
    folder.run(
        &["run", snapshot.to_str().unwrap(), "replay.litzwave"],
        true,
    );
    assert_eq!(fs::read(folder.0.join("replay.litzwave")).unwrap(), rows);

    source["variables"]["f_c"] = json!("1/0");
    fs::write(&path, source.to_string()).unwrap();
    let rejected = folder.run(&["start", file], false);
    assert_eq!(rejected["error"]["path"], "/variables/f_c");
    assert_eq!(rejected["error"]["reason"], "nonFinite");
    let run_count = fs::read_dir(run_path.parent().unwrap())
        .unwrap()
        .filter(|entry| entry.as_ref().unwrap().file_type().unwrap().is_dir())
        .count();
    assert_eq!(run_count, 1);
}

#[test]
fn rejects_invalid_ramp_formula_before_creating_a_run() {
    let folder = TestDirectory::new("invalid-ramp-formula");
    let mut circuit: Value =
        serde_json::from_slice(include_bytes!("../../../examples/control-signals.litzsim"))
            .unwrap();
    circuit["parts"]["RAMP1"]["parameters"]["slope_per_s"] = json!("-1");
    std::fs::write(folder.0.join("ramp.litzsim"), circuit.to_string()).unwrap();

    let rejected = folder.run(&["start", "ramp.litzsim"], false);
    assert_eq!(rejected["error"]["reason"], "domain");
    assert_eq!(
        rejected["error"]["path"],
        "/parts/RAMP1/parameters/slope_per_s"
    );
    assert!(!folder.0.join("runs").exists());
}

#[test]
fn variable_batches_preview_and_restore_through_file_commands() {
    use std::fs;
    let folder = TestDirectory::new("variable-batch");
    let file = "source.litzsim";
    let path = folder.0.join(file);
    let mut source: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    source["variables"] = json!({"f_c":"1k", "twice":"f_c+f_c"});
    source["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("f_c");
    source["parts"]["TF"] = json!({
        "type":"transferFunction",
        "parameters":{"expression":"twice/(s+f_c)", "initialState":[0.25]}
    });
    let original = serde_json::to_vec_pretty(&source).unwrap();
    fs::write(&path, &original).unwrap();
    fs::write(folder.0.join("previous.litzsim"), &original).unwrap();
    let inspect = || folder.run(&["inspect", file, "--json"], true);
    let before = inspect();
    let before_rev = before["revision"].as_str().unwrap();
    let assert_unchanged = || {
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(inspect(), before);
    };
    let run_batch = |command: &str, ops: Value, ok: bool| {
        fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
        folder.run(
            &[command, file, "--expect", before_rev, "--ops", "ops.json"],
            ok,
        )
    };

    let preview = run_batch(
        "preview",
        json!([
            {"op":"setSimulation","key":"timeStep_s","value":"1/(100*f_c)"},
            {"op":"setSimulation","key":"outputStep_s","value":"1/(20*f_c)"}
        ]),
        true,
    );
    assert_eq!(preview["revision"], before_rev);
    assert_eq!(preview["resolvedSimulation"]["timeStep_s"], 1e-5);
    assert_eq!(preview["resolvedSimulation"]["outputStep_s"], 5e-5);
    assert_unchanged();

    let schema = folder.run(&["apply", "--schema"], true)["schema"].to_string();
    assert!(
        schema.contains("setVariable")
            && schema.contains("removeVariable")
            && schema.contains("renameVariable")
    );
    let drawing = folder.run(&["layout", file, "--json"], true);
    for key in [
        "revision",
        "variables",
        "resolvedParameters",
        "transferFunctions",
    ] {
        assert_eq!(drawing[key], before[key], "{key}");
    }
    assert_eq!(
        before["variables"]["f_c"],
        json!({
            "kind":"number", "source":"1k", "value":1000.0,
            "uses":["/parts/R1/parameters/resistance_ohm","/parts/TF/parameters/expression","/variables/twice"]
        })
    );
    assert_eq!(
        before["variables"]["twice"]["uses"],
        json!(["/parts/TF/parameters/expression"])
    );
    assert_eq!(
        before["resolvedParameters"]["TF"]["numerator"],
        json!([2000.0])
    );
    assert_eq!(
        before["transferFunctions"]["TF"]["source"]["expression"],
        "twice/(s+f_c)"
    );
    assert_eq!(
        before["transferFunctions"]["TF"]["syntax"]["expression"][1]["kind"],
        "s"
    );

    let preview = run_batch(
        "preview",
        json!([
            {"op":"setVariable", "name":"f_c", "value":"2k"},
            {"op":"setParameter", "id":"TF", "key":"expression", "value":"2*twice/(s+f_c)"}
        ]),
        true,
    );
    assert_eq!(preview["revision"], before["revision"]);
    assert_eq!(preview["variables"]["twice"]["value"], 4000.0);
    assert_eq!(
        preview["resolvedParameters"]["R1"]["resistance_ohm"],
        2000.0
    );
    assert_eq!(
        preview["transferFunctions"]["TF"]["numerator"],
        json!([8000.0])
    );
    assert_eq!(
        preview["transferFunctions"]["TF"]["denominator"],
        json!([1.0, 2000.0])
    );
    assert_unchanged();
    let cycle = run_batch(
        "preview",
        json!([
            {"op":"setVariable", "name":"f_c", "value":"twice"}
        ]),
        false,
    );
    assert_eq!(cycle["error"]["reason"], "cycle");
    assert_eq!(cycle["error"]["path"], "/variables/twice");
    assert_eq!(cycle["error"]["chain"], json!(["f_c", "twice", "f_c"]));
    assert_unchanged();
    // Offsets are UTF-16 code units, so a screen can select the range directly.
    for (value, location) in [
        (
            "2*pi*10k\n  + 이득 * 3",
            json!({"reason":"invalidCharacter", "start":13, "end":15}),
        ),
        (
            "sqrtt(f_c)",
            json!({"reason":"unknownFunction", "start":0, "end":5}),
        ),
    ] {
        let failed = run_batch(
            "preview",
            json!([{"op":"setVariable", "name":"twice", "value":value}]),
            false,
        );
        assert_eq!(failed["error"]["reason"], "syntax");
        assert_eq!(failed["error"]["path"], "/variables/twice");
        assert_eq!(failed["error"]["expression"], location, "{failed}");
    }

    let in_use = run_batch(
        "apply",
        json!([
            {"op":"removeVariable", "name":"f_c"}
        ]),
        false,
    );
    assert_eq!(in_use["error"]["operation"], 1);
    assert_eq!(in_use["error"]["reason"], "inUse");
    assert_eq!(in_use["error"]["uses"], before["variables"]["f_c"]["uses"]);
    assert_unchanged();
    let wrong_value = run_batch(
        "apply",
        json!([
            {"op":"setParameter", "id":"C1", "key":"capacitance_F", "value":"-1u"},
            {"op":"setParameter", "id":"C1", "key":"initialVoltage_V", "value":2}
        ]),
        false,
    );
    assert_eq!(wrong_value["error"]["operation"], 1);
    assert_unchanged();

    let edited = run_batch(
        "apply",
        json!([
            {"op":"removeVariable", "name":"f_c"},
            {"op":"setParameter", "id":"TF", "key":"denominator", "value":[1,"corner"]},
            {"op":"setVariable", "name":"corner", "value":"2k"},
            {"op":"setVariable", "name":"twice", "value":"2*corner"},
            {"op":"setParameter", "id":"R1", "key":"resistance_ohm", "value":"corner"},
            {"op":"setParameter", "id":"TF", "key":"numerator", "value":["twice"]}
        ]),
        true,
    );
    let after = inspect();
    let after_rev = after["revision"].as_str().unwrap();
    assert_eq!(edited["receipt"]["afterRevision"], after_rev);
    assert_eq!(
        edited["receipt"]["changedVariables"],
        json!(["corner", "f_c", "twice"])
    );
    assert_eq!(edited["receipt"]["affectedParts"], json!(["R1", "TF"]));
    assert_eq!(
        after["variables"]["corner"]["uses"],
        json!([
            "/parts/R1/parameters/resistance_ohm",
            "/parts/TF/parameters/denominator/1",
            "/variables/twice"
        ])
    );
    assert_eq!(
        after["transferFunctions"]["TF"]["numerator"],
        json!([4000.0])
    );
    assert_eq!(
        after["transferFunctions"]["TF"]["source"]["numerator"],
        json!(["twice"])
    );
    assert_eq!(
        after["transferFunctions"]["TF"]["syntax"]["numerator"][0][0]["name"],
        "twice"
    );
    assert_eq!(
        after["transferFunctions"]["TF"]["syntax"]["denominator"][1][0]["name"],
        "corner"
    );
    let saved = fs::read(&path).unwrap();
    fs::write(folder.0.join("next.litzsim"), &saved).unwrap();
    let redo = [
        "redo",
        file,
        "--expect",
        before_rev,
        "--after",
        after_rev,
        "--next",
        "next.litzsim",
    ];
    assert_eq!(
        folder.run(&redo, false)["error"]["code"],
        "revisionConflict"
    );
    assert_eq!(fs::read(&path).unwrap(), saved);

    // A failed edit after a successful one leaves its snapshot usable for undo.
    fs::write(
        folder.0.join("ops.json"),
        r#"[{"op":"removeVariable","name":"corner"}]"#,
    )
    .unwrap();
    let failed = folder.run(
        &["apply", file, "--expect", after_rev, "--ops", "ops.json"],
        false,
    );
    assert_eq!(failed["error"]["reason"], "inUse");
    assert_eq!(fs::read(&path).unwrap(), saved);
    let undo = [
        "undo",
        file,
        "--expect",
        after_rev,
        "--before",
        before_rev,
        "--previous",
        "previous.litzsim",
    ];
    let undone = folder.run(&undo, true);
    assert_eq!(undone["receipt"]["afterRevision"], before_rev);
    assert_unchanged();
    assert_eq!(
        folder.run(&undo, false)["error"]["code"],
        "revisionConflict"
    );
    assert_unchanged();
    let redone = folder.run(&redo, true);
    assert_eq!(redone["receipt"]["afterRevision"], after_rev);
    assert_eq!(inspect(), after);
    assert_eq!(fs::read(&path).unwrap(), saved);
}

#[test]
fn serve_previews_candidate_and_redoes_post_edit_snapshot() {
    let folder = TestDirectory::new("serve-preview");
    let (mut child, mut input, mut output) = folder.serve();
    let mut request = |request: Value, ok: bool| -> Value {
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["ok"], ok, "{request}: {response}");
        response
    };

    let mut source: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rc.litzsim")).unwrap();
    source["variables"] = json!({"gain":1000.0, "unused":" 1k "});
    source["parts"]["R1"]["parameters"]["resistance_ohm"] = json!("gain");
    let folder = TestDirectory::new("numeric-variable-round-trip");
    let path = folder.0.join("source.litzsim");
    let original = source.to_string();
    assert!(original.contains(r#""gain":1000.0"#));
    std::fs::write(&path, &original).unwrap();
    let before = request(json!({"op":"inspect","file":path}), true);
    // JSON.stringify emits integral numbers without the fractional part.
    let mut source = before["document"].clone();
    source["variables"]["gain"] = json!(1000);
    let ops = json!([{"op":"setVariable", "name":"gain", "value":2000.0}]);
    let preview = request(
        json!({
            "op":"preview", "document":source, "expectedRevision":before["revision"], "ops":ops
        }),
        true,
    );
    assert_eq!(preview["revision"], before["revision"]);
    let round_tripped = request(json!({"op":"inspect","document":source}), true);
    assert_eq!(round_tripped["revision"], before["revision"]);
    assert_eq!(round_tripped["variables"]["unused"]["source"], " 1k ");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    assert_eq!(
        preview["resolvedParameters"]["R1"]["resistance_ohm"],
        2000.0
    );
    let invalid = request(
        json!({
            "op":"preview", "document":source, "expectedRevision":before["revision"],
            "ops":[{"op":"setParameter", "id":"R1", "key":"resistance_ohm", "value":"missing"}]
        }),
        false,
    );
    assert_eq!(invalid["error"]["reason"], "undefined");
    assert_eq!(
        invalid["error"]["path"],
        "/parts/R1/parameters/resistance_ohm"
    );

    let after = request(
        json!({
            "op":"apply", "document":source, "expectedRevision":before["revision"], "ops":ops
        }),
        true,
    );
    let after_rev = &after["receipt"]["afterRevision"];
    let mut edited = after["document"].clone();
    edited["variables"]["gain"] = json!(2000);
    let undone = request(
        json!({
            "op":"undo", "document":edited, "expectedAfter":after_rev,
            "expectedBefore":before["revision"], "previous":source
        }),
        true,
    );
    assert_eq!(undone["document"], before["document"]);
    let mut redo = json!({
        "op":"redo", "document":undone["document"], "expectedAfter":after_rev,
        "expectedBefore":before["revision"], "next":edited
    });
    let redone = request(redo.clone(), true);
    assert_eq!(redone["document"], after["document"]);
    assert_eq!(redone["layout"], after["layout"]);
    redo["next"] = before["document"].clone();
    assert_eq!(request(redo, false)["error"]["code"], "nextMismatch");
    let stale = request(
        json!({
            "op":"preview", "document":after["document"], "expectedRevision":before["revision"], "ops":ops
        }),
        false,
    );
    assert_eq!(stale["error"]["code"], "revisionConflict");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn pfc_junction_matches_serve_and_round_trips_as_one_edit() {
    use std::fs;
    let folder = TestDirectory::new("junction");
    let mut source: Value =
        serde_json::from_slice(include_bytes!("../../../examples/pfc-stage.litzsim")).unwrap();
    let scope = "PfcControl";
    let mut routes = source["subcircuits"][scope]["routes"].take();
    routes.as_object_mut().unwrap().remove("Duty1").unwrap();
    source["subcircuits"][scope]["routes"] = routes.clone();
    let file = "pfc-stage.litzsim";
    let path = folder.0.join(file);
    let original = serde_json::to_vec(&source).unwrap();
    fs::write(&path, &original).unwrap();
    fs::write(folder.0.join("before.litzsim"), &original).unwrap();
    let inspect = || folder.run(&["inspect", file, "--json", "--in", scope], true);
    let before = inspect();
    let revision = before["revision"].as_str().unwrap();
    let apply = |rev: &str, ops: Value, ok| {
        fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
        let args = [
            "apply", file, "--expect", rev, "--ops", "ops.json", "--in", scope,
        ];
        folder.run(&args, ok)
    };
    let ops = json!([{"op":"setNetRoute","netId":"Duty1","junctionGrid":[34,33]}]);
    assert_eq!(
        apply("stale", ops.clone(), false)["error"]["code"],
        "revisionConflict"
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    let edited = apply(revision, ops.clone(), true);
    let mut child = folder
        .command()
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let request = json!({
        "op":"apply","document":source,"in":scope,"expectedRevision":revision,"ops":ops
    });
    writeln!(child.stdin.take().unwrap(), "{request}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let served: Value = serde_json::from_slice(&output.stdout).unwrap();
    for field in ["document", "receipt", "layout"] {
        assert_eq!(edited[field], served[field], "{field}");
    }
    let automatic = folder.run(&["layout", "before.litzsim", "--json", "--in", scope], true);
    let junction = automatic["junctions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["netId"] == "Duty1")
        .unwrap();
    let at = [0, 1].map(|k| junction["at"][k].as_i64().unwrap() / 32);
    let ops = json!([{"op":"moveJunction","netId":"Duty1","atGrid":at,"toGrid":[34,33]}]);
    fs::write(folder.0.join("move.json"), ops.to_string()).unwrap();
    let direct = folder.run(
        &[
            "apply",
            "before.litzsim",
            "--expect",
            revision,
            "--ops",
            "move.json",
            "--in",
            scope,
        ],
        true,
    );
    assert_eq!(direct, edited);
    fs::write(folder.0.join("before.litzsim"), &original).unwrap();
    let route = json!({"points":[[34,30],[42,30],[26,33],[34,33],[34,36],[42,36]],"edges":[[0,1],[0,3],[2,3],[3,4],[4,5]],"pins":{"Cmp1H_inner.plus":1,"Cmp1L_inner.minus":5,"Duty1.out":2}});
    let mut fixed = routes.clone();
    fixed["Duty1"] = route;
    assert_eq!(edited["document"]["subcircuits"][scope]["routes"], fixed);
    assert_eq!(edited["receipt"]["nets"], json!({}));
    assert_eq!(
        edited["receipt"]["routeChanges"],
        json!([{"scope":scope,"netId":"Duty1","before":"auto","after":"fixed","reroutedPins":["Cmp1H_inner.plus","Cmp1L_inner.minus","Duty1.out"]}])
    );
    let layout = &edited["layout"];
    let net_ids = |routes: &Value| json!(routes.as_object().unwrap().keys().collect::<Vec<_>>());
    assert_eq!(automatic["fixedNetIds"], net_ids(&routes));
    assert_eq!(layout["fixedNetIds"], net_ids(&fixed));
    assert_eq!(layout["issues"], json!([]));
    assert!(
        layout["junctions"]
            .as_array()
            .unwrap()
            .contains(&json!({"netId":"Duty1","at":[1088,1056]}))
    );
    assert!(
        layout["jumps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|j| j["horizontalNetId"] != "Duty1" && j["verticalNetId"] != "Duty1")
    );
    let after = inspect();
    for key in ["pinNets", "resolvedPinNets", "measurements"] {
        assert!(before.get(key).is_some());
        assert_eq!(after[key], before[key]);
    }
    let rev = after["revision"].as_str().unwrap();
    assert_ne!(rev, revision);
    let saved = fs::read(&path).unwrap();
    fs::write(folder.0.join("after.litzsim"), &saved).unwrap();
    apply(rev, json!([]), true);
    assert_eq!(fs::read(&path).unwrap(), saved);
    let failed = apply(
        rev,
        json!([{"op":"setShowName","id":"Duty1","show":false},{"op":"dragSegment","netId":"Duty1",
            "segment":{"from":[1088,960],"to":[1088,1056],"terminals":["Cmp1H_inner.plus","Cmp1L_inner.minus"]},
            "deltaGrid":4}]),
        false,
    );
    assert_eq!(failed["error"]["operation"], 2);
    assert_eq!(failed["error"]["targetId"], "Duty1");
    assert_eq!(
        failed["error"]["sceneArea"],
        json!({"min":[1216,1040],"max":[1216,1056]})
    );
    assert_eq!(failed["error"]["reason"], "routeConflict");
    assert!(
        failed["error"]["message"]
            .as_str()
            .unwrap()
            .contains("clearNetRoute")
    );
    assert_eq!(fs::read(&path).unwrap(), saved);
    folder.run(
        &[
            "undo",
            file,
            "--expect",
            rev,
            "--before",
            revision,
            "--previous",
            "before.litzsim",
        ],
        true,
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    folder.run(
        &[
            "redo",
            file,
            "--expect",
            revision,
            "--after",
            rev,
            "--next",
            "after.litzsim",
        ],
        true,
    );
    assert_eq!(fs::read(&path).unwrap(), saved);
    let cleared = apply(rev, json!([{"op":"clearNetRoute","netId":"Duty1"}]), true);
    assert_eq!(cleared["layout"]["fixedNetIds"], net_ids(&routes));
    assert_eq!(cleared["document"]["subcircuits"][scope]["routes"], routes);
    assert_eq!(inspect()["revision"], revision);
}

fn port_route_case(nested: bool) -> Value {
    let sheet = json!({
        "parts":{
            "l":{"type":"ground","parameters":{},"showName":false},
            "r":{"type":"ground","parameters":{},"showName":false},
            "X1":{"type":"subcircuit","definition":"A","parameters":{},"showName":false}
        },
        "layout":{"l":{"x":-6,"y":3},"r":{"x":6,"y":3},"X1":{"x":0,"y":0}},
        "nets":{"a":["l.ref","r.ref"]},
        "routes":{"a":{"points":[[-6,2],[6,2]],"edges":[[0,1]],"pins":{"l.ref":0,"r.ref":1}}}
    });
    // A legacy version would force a migration even when the routes are unchanged.
    let current = json!(litzsim_core::circuit::Document::new());
    let mut source = json!({
        "version":current["version"],"simulation":{"timeStep_s":1e-6,"stopTime_s":0.001},
        "parts":{},"layout":{},"nets":{},
        "subcircuits":{"A":{
            "parts":{"P":{"type":"port","parameters":{"side":"left"}}},
            "layout":{"P":{"x":0,"y":0}},"nets":{}
        }}
    });
    if !nested {
        source
            .as_object_mut()
            .unwrap()
            .extend(sheet.as_object().unwrap().clone());
    } else {
        source["subcircuits"]["Parent"] = sheet;
    }
    source
}

#[test]
fn port_edits_check_fixed_wires_in_each_using_sheet_before_saving() {
    let folder = TestDirectory::new("port-route");
    let file = "case.litzsim";
    let path = folder.0.join(file);
    for prefix in ["", "/subcircuits/Parent"] {
        let mut source = port_route_case(!prefix.is_empty());
        let bytes = serde_json::to_vec(&source).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let before = folder.run(&["inspect", file, "--json"], true);
        let apply = |op: Value, ok| {
            let ops = json!([{"op":"setVariable","name":"gain","value":1},op]);
            std::fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
            folder.run(
                &[
                    "apply",
                    file,
                    "--expect",
                    before["revision"].as_str().unwrap(),
                    "--ops",
                    "ops.json",
                    "--in",
                    "A",
                ],
                ok,
            )
        };
        let scope = if prefix.is_empty() {
            None
        } else {
            Some("Parent")
        };
        for op in [
            json!({"op":"setParameter","id":"P","key":"side","value":"bottom"}),
            json!({"op":"add","type":"port","grid":[0,5]}),
        ] {
            let response = apply(op, true);
            assert_eq!(
                response["receipt"]["routeChanges"],
                json!([{
                    "scope":scope,"netId":"a","before":"fixed","after":"auto",
                    "reroutedPins":[],"yielded":true
                }])
            );
            assert!(
                response["document"]
                    .pointer(&format!("{prefix}/routes"))
                    .is_none()
            );
            let saved = folder.run(&["inspect", file, "--json"], true);
            assert_eq!(saved["document"], response["document"]);
            assert_eq!(
                saved["document"].pointer(&format!("{prefix}/nets")),
                source.pointer(&format!("{prefix}/nets"))
            );
            std::fs::write(&path, &bytes).unwrap();
        }
        // A clear side is still editable and leaves the fixed tree alone.
        let safe = apply(
            json!({"op":"setParameter","id":"P","key":"side","value":"top"}),
            true,
        );
        let route_path = format!("{prefix}/routes");
        assert_eq!(
            safe["document"].pointer(&route_path).unwrap(),
            source.pointer(&route_path).unwrap()
        );

        let routes = source.pointer_mut(&route_path).unwrap();
        *routes = json!({"WRONG":routes["a"]});
        std::fs::write(&path, source.to_string()).unwrap();
        let invalid = folder.run(&["inspect", file, "--json"], false);
        assert_eq!(invalid["error"]["path"], format!("{route_path}/WRONG"));
    }
}

#[test]
fn port_import_checks_nested_users_before_saving() {
    let folder = TestDirectory::new("port-import");
    let file = "target.litzsim";
    let path = folder.0.join(file);
    let mut target = port_route_case(true);
    target["subcircuits"]["B"] = target["subcircuits"]["A"].clone();
    let parent = &mut target["subcircuits"]["Parent"];
    parent["parts"]["X2"] = json!({"type":"subcircuit","definition":"B","parameters":{}});
    parent["layout"]["X2"] = json!({"x":30,"y":0});
    target["parts"]["U"] = json!({"type":"subcircuit","definition":"Parent","parameters":{}});
    target["layout"]["U"] = json!({"x":0,"y":0});
    let bytes = serde_json::to_vec(&target).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let before = folder.run(&["layout", file, "--json", "--in", "Parent"], true);
    assert_eq!(before["issues"], json!([]));
    let revision = before["revision"].as_str().unwrap();
    let check = |response: Value, operation: usize, obstacle: &str| {
        let error = &response["error"];
        assert_eq!(error["code"], "operationFailed");
        assert_eq!(error["operation"], operation);
        assert_eq!(error["reason"], "routeConflict");
        assert_eq!(error["targetId"], "a");
        assert_eq!(error["path"], "/subcircuits/Parent/routes/a");
        assert!(
            error["message"].as_str().unwrap().contains(obstacle),
            "{error}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    };

    let mut source = json!({
        "version":target["version"],"simulation":target["simulation"],"parts":{},"layout":{},"nets":{},
        "subcircuits":{"A":target["subcircuits"]["A"]}
    });
    let replace = |source: &Value, name: &str| {
        std::fs::write(folder.0.join("source.litzsim"), source.to_string()).unwrap();
        folder.run(
            &[
                "import",
                file,
                "--expect",
                revision,
                "--name",
                name,
                "--from",
                "source.litzsim",
                "--replace",
            ],
            false,
        )
    };
    source["subcircuits"]["A"]["parts"]["P"]["parameters"]["side"] = json!("bottom");
    check(replace(&source, "A"), 1, "pin X1.P");

    // X2 uses the later replacement, but only X1 collides.
    let mut b = target["subcircuits"]["B"].clone();
    b["parts"]["P"]["parameters"]["side"] = json!("top");
    let ops = json!([
        {"op":"importSubcircuit","bundle":source["subcircuits"],"source":{"file":"source.litzsim","definition":"A"},"replace":true},
        {"op":"importSubcircuit","bundle":{"B":b},"source":{"file":"source.litzsim","definition":"B"},"replace":true}
    ]);
    std::fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
    check(
        folder.run(
            &["apply", file, "--expect", revision, "--ops", "ops.json"],
            false,
        ),
        1,
        "pin X1.P",
    );
    let a = &mut source["subcircuits"]["A"];
    a["parts"]["P"]["parameters"]["side"] = json!("left");
    a["parts"]["Q"] = json!({"type":"port","parameters":{"side":"left"}});
    a["layout"]["Q"] = json!({"x":0,"y":5});
    check(replace(&source, "A"), 1, "symbol X1");

    // A can also be replaced as a dependency of a newly imported definition.
    source["subcircuits"]["Wrapper"] = json!({
        "parts":{"Y":{"type":"subcircuit","definition":"A","parameters":{}}},
        "layout":{"Y":{"x":0,"y":0}},"nets":{}
    });
    check(replace(&source, "Wrapper"), 1, "symbol X1");

    // K exists only during this batch. Its final rename is still a port edit.
    let ops = json!([
        {"op":"rename","id":"P","newId":"K"},
        {"op":"setParameter","id":"K","key":"side","value":"bottom"},
        {"op":"rename","id":"K","newId":"Z"}
    ]);
    std::fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
    let result = folder.run(
        &[
            "apply", file, "--expect", revision, "--ops", "ops.json", "--in", "A",
        ],
        true,
    );
    assert_eq!(result["receipt"]["renamed"]["P"], "Z");
    assert_eq!(
        result["receipt"]["routeChanges"],
        json!([{
            "scope":"Parent","netId":"a","before":"fixed","after":"auto",
            "reroutedPins":[],"yielded":true
        }])
    );
    assert_eq!(
        folder.run(&["layout", file, "--json", "--in", "Parent"], true)["issues"],
        json!([])
    );
}

#[test]
fn shared_transfer_edits_are_atomic_and_project_the_same_sources_after_reopening() {
    let folder = TestDirectory::new("shared-transfer");
    let file = "controller.litzsim";
    let path = folder.0.join(file);
    let mut source: Value =
        serde_json::from_slice(include_bytes!("../../../examples/buck-s-variables.litzsim"))
            .unwrap();
    source["parts"]["TF2"] =
        json!({"type":"transferFunction","parameters":{"expression":"Gc","initialState":[0]}});
    std::fs::write(&path, source.to_string()).unwrap();
    let inspect = || folder.run(&["inspect", file, "--json"], true);
    let apply = |ops: Value, ok| {
        std::fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
        folder.run(
            &[
                "apply",
                file,
                "--expect",
                inspect()["revision"].as_str().unwrap(),
                "--ops",
                "ops.json",
            ],
            ok,
        )
    };
    let edited = apply(
        json!([
            {"op":"setVariable","name":"Gc","value":"tf([Kp, Ki], [1,0])"},
            {"op":"renameVariable","name":"Ki","newName":"integral"},
            {"op":"setVariable","name":"integral","value":80}
        ]),
        true,
    );
    let after = inspect();
    let layout = folder.run(&["layout", file, "--json"], true);
    for key in ["variables", "transferFunctions", "resolvedParameters"] {
        assert_eq!(after[key], layout[key]);
        assert_eq!(after[key], edited["layout"][key]);
    }
    let gc = &after["variables"]["Gc"];
    assert_eq!(gc["kind"], "transfer");
    assert_eq!(gc["source"], "tf([Kp, integral], [1,0])");
    assert_eq!(
        gc["syntax"][4],
        json!({"kind":"tf","numerator":[0,1],"denominator":[2,3]})
    );
    assert!(gc.get("value").is_none());
    assert_eq!(
        after["variables"]["integral"]["uses"],
        json!(["/variables/Gc"])
    );
    assert_eq!(
        after["transferFunctions"]["TF2"]["numerator"],
        json!([0.02, 80.0])
    );
    assert_eq!(after["transferFunctions"]["TF2"]["directFeedthrough"], true);
    assert_eq!(
        after["transferFunctions"]["TF1"]["directFeedthrough"],
        false
    );
    assert_eq!(
        after["transferFunctions"]["TF1"]["numerator"][1],
        80.0 * after["variables"]["wc"]["value"].as_f64().unwrap()
    );
    assert_eq!(edited["receipt"]["affectedParts"], json!(["TF1", "TF2"]));
    let saved = std::fs::read(&path).unwrap();
    for (op, reason) in [
        (json!({"op":"removeVariable","name":"integral"}), "inUse"),
        (
            json!({"op":"setVariable","name":"Gc","value":"Gf^2"}),
            "domain",
        ),
    ] {
        let failed = apply(json!([op]), false);
        assert_eq!(failed["error"]["reason"], reason);
        assert_eq!(failed["error"]["operation"], 1);
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        assert_eq!(inspect(), after);
    }
}

// Keep the two original grid points bracketing the worst crossing (#811).
fn sampled_preview(position: Option<f64>, analog: bool, center: bool, target: bool) {
    let folder = TestDirectory::new("sampled-feedback");
    let mut doc: Value =
        serde_json::from_slice(include_bytes!("../../../examples/buck-ac-sweep.litzsim")).unwrap();
    doc.as_object_mut().unwrap().remove("routes");
    let current = position.is_some();
    if let Some(soc) = position {
        doc["nets"]["output"] = json!(["VS.n", "C1.p", "R1.p", "VC.p"]);
        doc["nets"]["ground"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v != "VS.n");
        doc["nets"]["sense"] = json!(["L1.n", "VS.p"]);
        let parts = &mut doc["parts"];
        parts["VS"]["type"] = json!("currentSensor");
        parts["R1"]["parameters"]["resistance_ohm"] = json!(5);
        parts["REF"]["parameters"]["value"] = json!(0.5);
        parts["PI"]["parameters"]["kp"] = json!(0.2);
        parts["PI"]["parameters"]["ki"] = json!(900);
        parts["ZOH_V"]["parameters"]["soc"] = if center {
            json!({"mode":"onCenter","pwm":"PWM"})
        } else {
            json!({"mode":"pwm","pwm":"PWM","position":soc})
        };
    } else if analog {
        for key in ["parts", "layout"] {
            doc[key].as_object_mut().unwrap().remove("ZOH_V");
        }
        doc["nets"].as_object_mut().unwrap().remove("feedback");
        doc["nets"]["injected"] = json!(["INJ.out", "ERR.in2"]);
    }
    let sweep = |file: &str, d: &Value| {
        std::fs::write(folder.0.join(file), d.to_string()).unwrap();
        let (low, high) = if current {
            ("923.9248987111454", "1000")
        } else {
            ("500", "582.9572005899158")
        };
        let mut args = vec![
            "ac-sweep",
            file,
            "--from-hz",
            low,
            "--to-hz",
            high,
            "--points",
            "2",
            "--peak",
            "0.01",
            "--jobs",
            "1",
        ];
        if target {
            args.extend(["--block", "PI"])
        } else {
            args.extend(["--inject", "INJ", "--loop"])
        }
        folder.run(&args, true)
    };
    let table = sweep("base.litzsim", &doc);
    let id = table["sweepId"].as_str().unwrap();
    let rev = table["baseRevision"].as_str().unwrap();
    let kp = if current { 0.78 } else { 0.05 };
    std::fs::write(
        folder.0.join("ops.json"),
        json!([{"op":"setParameter","id":"PI","key":"kp","value":kp}]).to_string(),
    )
    .unwrap();
    let preview = || {
        folder.run(
            &[
                "tuning-preview",
                "base.litzsim",
                "--sweep",
                id,
                "--expect",
                rev,
                "--block",
                "PI",
                "--ops",
                "ops.json",
            ],
            true,
        )
    };
    let predicted = preview();
    assert_ne!(predicted["summary"]["incomplete"], true);
    let corrected = current && !center;
    assert_eq!(!table["rows"][0]["sampledFeedback"].is_null(), corrected);
    assert_eq!(
        predicted["predictionMethod"] == "sampledFeedback",
        corrected
    );
    if center {
        assert_eq!(predicted["advisory"], "sampledRipple");
        return;
    }
    doc["parts"]["PI"]["parameters"]["kp"] = json!(kp);
    let measured = sweep("edited.litzsim", &doc);
    let value = |d: &Value, key: &str| d["summary"][key].as_f64().unwrap();
    let f = "gainCrossover_Hz";
    let pm = "phaseMargin_deg";
    assert!((value(&predicted, f) / value(&measured, f) - 1.).abs() <= 0.02);
    assert!((value(&predicted, pm) - value(&measured, pm)).abs() <= 2.);
    if !current {
        // Check the complex PI ratio at each original bin. The old
        // two-point log interpolation was not a measured crossing.
        let rows = predicted["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        for (old, new) in table["rows"].as_array().unwrap().iter().zip(rows) {
            let w = std::f64::consts::TAU * old["frequency_Hz"].as_f64().unwrap();
            let (x, y) = if analog {
                (0., -125. / w)
            } else {
                let h = 1. / 10000.;
                (125. * h / 2., -125. * h / 2. / (w * h / 2.).tan())
            };
            let db = 20. * ((kp + x).hypot(y) / (0.025 + x).hypot(y)).log10();
            let deg = (y.atan2(kp + x) - y.atan2(0.025 + x)).to_degrees();
            assert!(
                (new["gain_dB"].as_f64().unwrap() - old["gain_dB"].as_f64().unwrap() - db).abs()
                    < 1e-8
            );
            let diff =
                new["phase_deg"].as_f64().unwrap() - old["phase_deg"].as_f64().unwrap() - deg;
            assert!(((diff + 180.).rem_euclid(360.) - 180.).abs() < 1e-8);
        }
        return;
    }
    let goal = folder.run(
        &[
            "tuning-preview",
            "base.litzsim",
            "--sweep",
            id,
            "--expect",
            rev,
            "--block",
            "PI",
            "--frequency-hz",
            "923.9248987111454",
            "--phase-margin-deg",
            "45",
        ],
        true,
    );
    assert_eq!(goal["predictionMethod"], "responseRatio");
    let path = folder.0.join("runs/base/sweeps").join(format!("{id}.json"));
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let check = |copy: &Value| {
        std::fs::write(&path, copy.to_string()).unwrap();
        preview()
    };
    for warning in ["clipped", "weakResponse", "unsettled"] {
        let mut copy = saved.clone();
        copy["rows"][0]["warnings"] = json!([warning]);
        let gap = check(&copy);
        assert_eq!(gap["rows"][0]["error"]["code"], warning);
        assert_eq!(gap["summary"]["incomplete"], true);
        assert_eq!(gap["gainCrossings"], json!([]));
        assert_eq!(gap["summary"]["phaseMarginStatus"], "none");
        assert!(
            gap["warningMessages"][0]
                .as_str()
                .unwrap()
                .contains("주입 크기")
        );
    }
    let mut odd = saved.clone();
    odd["rows"][0]["sampledFeedback"]["valid"] = json!(false);
    odd["rows"][0]["sampledFeedback"]["reason"] = json!("missingWindow");
    assert_eq!(check(&odd)["rows"][0]["error"]["code"], "missingWindow");
    let mut copy = saved.clone();
    copy["rows"][0]["sampledFeedback"]["windowDelta"] = json!(1.);
    assert_eq!(
        check(&copy)["rows"][0]["error"]["code"],
        "uncertainFeedback"
    );
    // At 1 kHz Q = 1 + B0 / (Kp1 - Kp0) makes D zero.
    copy["rows"][1]["sampledFeedback"]["q"] =
        json!({"re":1.+0.245/0.58,"im":-0.045/(std::f64::consts::PI/10.).tan()/0.58});
    assert_eq!(
        check(&copy)["rows"][1]["error"]["code"],
        "smallFeedbackDenominator"
    );
    for row in copy["rows"].as_array_mut().unwrap() {
        row.as_object_mut().unwrap().remove("sampledFeedback");
    }
    let legacy = check(&copy);
    assert_eq!(legacy["predictionMethod"], "responseRatio");
    assert_eq!(legacy["advisory"], "sampledRipple");
    assert_ne!(
        legacy["rows"][1]["phase_deg"],
        predicted["rows"][1]["phase_deg"]
    );
}

#[test]
fn tuning_fixed_current_feedback() {
    sampled_preview(Some(0.4), false, false, false)
}
#[test]
fn tuning_fixed_current_target() {
    sampled_preview(Some(0.25), false, false, true)
}
#[test]
fn tuning_center_keeps_existing_advice() {
    sampled_preview(Some(0.4), false, true, false)
}
#[test]
fn tuning_voltage_retains_response_ratio() {
    sampled_preview(None, false, false, false)
}
#[test]
fn tuning_analog_retains_response_ratio() {
    sampled_preview(None, true, false, false)
}

#[test]
fn tuning_preview_and_candidates_match_serve_after_reopening_and_applying() {
    let folder = TestDirectory::new("tuning");
    let file = folder.0.join("buck.litzsim");
    std::fs::write(
        &file,
        include_bytes!("../../../examples/buck-ac-sweep.litzsim"),
    )
    .unwrap();
    let sweep = |selection: &[&str]| {
        let mut args = vec!["ac-sweep", "buck.litzsim"];
        args.extend_from_slice(selection);
        args.extend_from_slice(&[
            "--from-hz",
            "120",
            "--to-hz",
            "120",
            "--peak",
            "0.05",
            "--jobs",
            "1",
        ]);
        folder.run(&args, true)
    };
    // The grid alone predicts 6.003 dB. The confirmed 4.617 dB must
    // trigger the warning even when the coarse grid misses it.
    let coarse = folder.run(
        &[
            "ac-sweep",
            "buck.litzsim",
            "--block",
            "PI",
            "--points",
            "11",
        ],
        true,
    );
    assert_eq!(coarse["summary"]["gainMarginStatus"], "confirmed");
    assert!((coarse["summary"]["gainMargin_dB"].as_f64().unwrap() - 4.617).abs() < 0.02);
    let candidates = folder.run(
        &[
            "tuning-candidates",
            "buck.litzsim",
            "--sweep",
            coarse["sweepId"].as_str().unwrap(),
            "--expect",
            coarse["baseRevision"].as_str().unwrap(),
        ],
        true,
    );
    assert!(candidates["measuredWarning"].is_string());
    let table = sweep(&["--inject", "INJ", "--loop"]);
    let id = table["sweepId"].as_str().unwrap();
    let rev = table["baseRevision"].as_str().unwrap();
    let (mut serve, mut input, mut output) = folder.serve();
    let mut request = |value: Value| -> Value {
        writeln!(input, "{value}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    assert!(table.get("measuredDocument").is_none());
    let saved = folder.run(&["runs", "buck.litzsim", "--sweep", id], true);
    let mut public = table.clone();
    public.as_object_mut().unwrap().remove("ok");
    assert_eq!(saved["sweep"], public);
    let path = folder.0.join("runs/buck/sweeps").join(format!("{id}.json"));
    let stored: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let original = &stored["measuredDocument"];
    assert!(original.is_object());
    for (op, copy) in [("acTarget", false), ("acTargetCopy", true)] {
        let mut args = vec![
            "ac-target",
            "buck.litzsim",
            "--block",
            "PI",
            "--output",
            "L1_A",
            "--reference",
            "PI_out",
        ];
        if copy {
            args.push("--copy");
        }
        let reply = folder.run(&args, true);
        assert_eq!(reply["selection"]["selected"]["kind"], "custom");
        assert_eq!(reply.get("sweep").is_some(), copy);
        assert_eq!(
            request(
                json!({"op":op,"document":original,"target":{"blockId":"PI","output":"L1_A","reference":"PI_out"}})
            ),
            reply
        );
    }
    let mut query = json!({"op":"tuningCandidates","file":file,"sweepId":id,
        "expectedRevision":rev,"document":original});
    let list = folder.run(
        &[
            "tuning-candidates",
            "buck.litzsim",
            "--sweep",
            id,
            "--expect",
            rev,
        ],
        true,
    );
    assert_eq!(request(query.clone()), list);
    let c = &list["candidates"][0];
    assert_eq!(c["before"], json!(["ERR"]));
    assert_eq!(c["after"], json!(["PWM"]));
    query["op"] = json!("tuningPreview");
    query["blockId"] = json!("PI");
    query["goal"] = json!({"frequency_Hz":120,"phaseMargin_deg":94});
    let preview = |revision: &str, ok| {
        folder.run(
            &[
                "tuning-preview",
                "buck.litzsim",
                "--sweep",
                id,
                "--expect",
                revision,
                "--block",
                "PI",
                "--frequency-hz",
                "120",
                "--phase-margin-deg",
                "94",
            ],
            ok,
        )
    };
    let r = preview(rev, true);
    assert_eq!(request(query.clone()), r);
    let mut edit = query.clone();
    edit.as_object_mut().unwrap().remove("goal");
    edit["ops"] = r["ops"].clone();
    edit["only"] = json!("summary,warnings,ops,in");
    let short = request(edit);
    assert_eq!(short["summary"], r["summary"]);
    assert!(short.get("rows").is_none());
    std::fs::write(folder.0.join("ops.json"), r["ops"].to_string()).unwrap();
    let applied = folder.run(
        &[
            "apply",
            "buck.litzsim",
            "--expect",
            rev,
            "--ops",
            "ops.json",
        ],
        true,
    );
    let next = applied["receipt"]["afterRevision"].as_str().unwrap();
    assert_eq!(preview(rev, false)["error"]["code"], "revisionConflict");
    query["document"] = applied["document"].clone();
    assert_eq!(request(query.clone())["error"]["code"], "revisionConflict");
    query["expectedRevision"] = json!(next);
    assert_eq!(request(query.clone())["rows"], r["rows"]);
    assert_eq!(preview(next, true)["rows"], r["rows"]);
    let mut drawing = query.clone();
    drawing["document"]["parts"]["ERR"]["parameters"]["iconShape"] = json!("rectangular");
    drawing["document"]["layout"]["ERR"]["x"] = json!(3);
    drawing["document"]["nets"]["error"]
        .as_array_mut()
        .unwrap()
        .reverse();
    drawing["expectedRevision"] =
        request(json!({"op":"acSweepPreview","document":drawing["document"]}))["revision"].clone();
    assert_eq!(request(drawing)["rows"], r["rows"]);
    let mut changed = query["document"].clone();
    changed["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(5.);
    query["expectedRevision"] =
        request(json!({"op":"acSweepPreview","document":changed}))["revision"].clone();
    query["document"] = changed;
    let rejected = request(query);
    assert_eq!(rejected["error"]["code"], "circuitChanged");
    assert!(rejected["error"]["paths"].to_string().contains("R1"));
    drop(input);
    assert!(serve.wait().unwrap().success());
    // Public data without the measured source cannot be used as a saved file.
    std::fs::write(&path, table.to_string()).unwrap();
    assert_eq!(preview(next, false)["error"]["code"], "ioError");
    std::fs::write(&path, stored.to_string()).unwrap();
    std::fs::write(&file, original.to_string()).unwrap();
    assert_eq!(preview(rev, true), r);

    // Store the plant pair first, with no injection in the authored circuit.
    // Both previews must use the measured loop and edit the original PI.
    let mut auto = original.clone();
    for key in ["parts", "layout"] {
        auto[key].as_object_mut().unwrap().remove("INJ");
    }
    auto["nets"].as_object_mut().unwrap().remove("injected");
    auto["nets"]["voltage_sense"] = json!(["VS.out", "ZOH_V.in"]);
    auto["nets"]
        .as_object_mut()
        .unwrap()
        .remove("voltage_sense_2");
    std::fs::write(&file, auto.to_string()).unwrap();
    let plant = sweep(&["--block", "PI", "--output", "VC_V", "--reference", "PI_out"]);
    assert_eq!(plant["settings"]["mode"], "transfer");
    let id = plant["sweepId"].as_str().unwrap();
    let rev = plant["baseRevision"].as_str().unwrap();
    let saved = folder.0.join("runs/buck/sweeps").join(format!("{id}.json"));
    let bytes = std::fs::read(&saved).unwrap();
    let candidates = folder.run(
        &[
            "tuning-candidates",
            "buck.litzsim",
            "--sweep",
            id,
            "--expect",
            rev,
        ],
        true,
    );
    assert_eq!(candidates["candidates"], list["candidates"]);
    for args in [
        &["--frequency-hz", "120", "--phase-margin-deg", "94"][..],
        &["--ops", "ops.json"],
    ] {
        let mut command = vec![
            "tuning-preview",
            "buck.litzsim",
            "--sweep",
            id,
            "--expect",
            rev,
            "--block",
            "PI",
        ];
        command.extend_from_slice(args);
        let plan = folder.run(&command, true);
        assert_eq!(plan["ops"], r["ops"]);
        assert_eq!(plan["rows"], r["rows"]);
        assert!(!plan.to_string().contains("TuneAc"));
    }
    assert_eq!(std::fs::read(saved).unwrap(), bytes);
}

#[test]
fn tuning_map_preview_returns_reusable_copies_without_touching_the_input() {
    let dir = TestDirectory::new("tuning-map");
    let file = dir.0.join("input.litzsim");
    let bytes = include_bytes!("../../../examples/buck-voltage-loop.litzsim");
    std::fs::write(&file, bytes).unwrap();
    let call = |mode| {
        dir.run(
            &["tuning-map", "input.litzsim", "--block", "PI", mode],
            true,
        )
    };
    let check = call("--check");
    let preview = call("--preview");
    let copies = call("--copies");
    assert_eq!(check["selection"], copies["selection"]);
    assert!(check.get("loop").is_none());
    assert!(preview.get("step").is_none());
    assert_eq!(preview["loop"], copies["loop"]);
    assert_eq!(copies["selection"]["sum"], "ERR");
    assert_eq!(copies["selection"]["kp"]["path"], "/parts/PI/parameters/kp");
    for name in ["step", "sweep"] {
        std::fs::write(dir.0.join("copy.litzsim"), copies[name].to_string()).unwrap();
        let result = dir.run(&["step-response", "copy.litzsim", "--preview"], true);
        if name == "step" {
            assert_eq!(result["loops"][0], copies["loop"]);
        } else {
            assert_eq!(
                result["loops"][0]["injections"][0],
                copies["selection"]["injection"]
            );
        }
    }
    assert_eq!(std::fs::read(file).unwrap(), bytes);
}

#[test]
fn tuning_map_reuses_only_the_same_revision_and_matches_independent_steps_in_any_order() {
    let dir = TestDirectory::new("map-grid");
    let file = dir.0.join("buck.litzsim");
    let bytes = include_bytes!("../../../examples/buck-ac-sweep.litzsim");
    std::fs::write(&file, bytes).unwrap();
    let map = |settings: Value, ok| {
        std::fs::write(dir.0.join("map.json"), settings.to_string()).unwrap();
        dir.run(
            &[
                "tuning-map",
                "buck.litzsim",
                "--block",
                "PI",
                "--request",
                "map.json",
            ],
            ok,
        )
    };
    let failed = map(json!({"step":{"duration_s":0.0005}}), false);
    assert_eq!(failed["error"]["code"], "unsettledBaseline");
    assert!(failed.get("sweepId").is_none());
    assert_eq!(failed["rows"], json!([]));
    let first = map(
        json!({"jobs":2,"sweep":{"from_Hz":100,"to_Hz":150},
        "frequencies_Hz":[100,120,150,180],"phaseMargins_deg":[94]}),
        true,
    );
    assert_eq!(first["basis"], "sample");
    assert_eq!(first["rows"][3]["error"]["reason"], "unmeasuredGoal");
    assert!(first["rows"][3]["runId"].is_null());
    let zoom = json!({"sweepId":first["sweepId"],"jobs":1,
        "frequencies_Hz":[150,120,110,100],"phaseMargins_deg":[94]});
    let second = map(zoom.clone(), true);
    assert_eq!(second["sweep_s"], 0.);
    assert_eq!(second["before"]["reused"], true);
    assert_eq!(second["sweepId"], first["sweepId"]);
    assert_eq!(second["rows"][2]["status"], "completed");
    let separate = dir.run(
        &[
            "ac-sweep",
            "buck.litzsim",
            "--inject",
            "INJ",
            "--loop",
            "--to-hz",
            "150",
        ],
        true,
    );
    assert_eq!(first["measured"], separate["summary"]);
    for (i, j) in [(0, 3), (1, 1), (2, 0)] {
        let mut row = first["rows"][i].clone();
        let mut again = second["rows"][j].clone();
        for r in [&mut row, &mut again] {
            for key in ["caseId", "runId", "runDirectory", "runDirectoryReason"] {
                r.as_object_mut().unwrap().remove(key);
            }
        }
        assert_eq!(row, again);
        let preview = dir.run(
            &[
                "tuning-preview",
                "buck.litzsim",
                "--sweep",
                separate["sweepId"].as_str().unwrap(),
                "--expect",
                first["baseRevision"].as_str().unwrap(),
                "--block",
                "PI",
                "--frequency-hz",
                &row["goal"]["frequency_Hz"].to_string(),
                "--phase-margin-deg",
                "94",
            ],
            true,
        );
        assert_eq!(row["applyOps"], preview["ops"]);
        assert_eq!(row["summary"], preview["summary"]);
        std::fs::write(
            dir.0.join("step.json"),
            json!({"compareOps":preview["ops"],"averages":true}).to_string(),
        )
        .unwrap();
        let pair = dir.run(
            &["step-response", "buck.litzsim", "--request", "step.json"],
            true,
        );
        let after = &pair["rows"][1];
        for key in ["preAverages", "averages"] {
            assert_eq!(row[key], after[key]);
        }
        for key in [
            "preStepInBand",
            "peak",
            "settled_s",
            "over",
            "under",
            "warnings",
        ] {
            assert_eq!(row["meanMetrics"][key], after[key]);
        }
    }
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    let mut changed: Value = serde_json::from_slice(bytes).unwrap();
    changed["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(12);
    std::fs::write(file, changed.to_string()).unwrap();
    assert_eq!(map(zoom, false)["error"]["code"], "revisionConflict");
}

#[test]
fn tuning_map_compares_period_start_current_despite_mean_offset() {
    let dir = TestDirectory::new("map-soc");
    let mut doc: Value =
        serde_json::from_str(include_str!("../../../examples/buck-dual-loop.litzsim")).unwrap();
    doc["parts"]["ZOH_I"]["parameters"]["soc"] = json!({"mode":"pwm","position":0,"pwm":"PWM"});
    std::fs::write(dir.0.join("buck.litzsim"), doc.to_string()).unwrap();
    let settings = json!({"sweep":{"from_Hz":5000,"to_Hz":5000},
        "frequencies_Hz":[5000],"phaseMargins_deg":[50,60],
        "step":{"start_s":0.012,"duration_s":0.006}});
    std::fs::write(dir.0.join("settings.json"), settings.to_string()).unwrap();
    let measure = || {
        dir.run(
            &[
                "tuning-map",
                "buck.litzsim",
                "--block",
                "PI_I",
                "--request",
                "settings.json",
            ],
            true,
        )
    };
    let table = measure();
    doc["parts"]["ZOH_I"]["parameters"]["soc"] =
        json!({"mode":"fixed","frequency_Hz":200000,"phase_deg":0});
    std::fs::write(dir.0.join("buck.litzsim"), doc.to_string()).unwrap();
    let twice = measure();
    assert_eq!(twice["before"], table["before"]);
    assert_eq!(twice["rows"], table["rows"]);
    doc["parts"]["ZOH_I"]["parameters"]["soc"]["frequency_Hz"] = json!(50000);
    std::fs::write(dir.0.join("buck.litzsim"), doc.to_string()).unwrap();
    let rejected = dir.run(
        &["tuning-map", "buck.litzsim", "--block", "PI_I", "--check"],
        false,
    );
    assert_eq!(rejected["error"]["reason"], "fastPi");
    assert_eq!(rejected["error"]["targetId"], "PI_I");
    assert_eq!(rejected["error"]["relatedIds"], json!(["ZOH_I"]));
    assert_eq!(table["basis"], "sample");
    assert_eq!(table["rows"].as_array().unwrap().len(), 2);
    for row in [&table["before"], &table["rows"][0], &table["rows"][1]] {
        assert_eq!(row["preStepInBand"], true);
        assert!(row["settled_s"].is_number());
        assert_eq!(row["meanMetrics"]["preStepInBand"], false);
        assert!(row["meanMetrics"]["settled_s"].is_null());
        assert!(
            row["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["code"] == "meanOutsideBand")
        );
        let peak = row["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_f64().unwrap())
            .fold(f64::NEG_INFINITY, f64::max);
        assert_eq!(row["peak"], peak);
    }
    assert_ne!(table["rows"][0]["overRatio"], table["rows"][1]["overRatio"]);
    assert_ne!(table["rows"][0]["settled_s"], table["rows"][1]["settled_s"]);
}

#[test]
fn tuning_map_refines_a_narrow_sweep_and_preserves_ten_user_runs_even_on_stop() {
    use sha2::{Digest, Sha256};
    use std::fs;
    let dir = TestDirectory::new("map-retention");
    let file = dir.0.join("buck.litzsim");
    let bytes = include_bytes!("../../../examples/buck-voltage-loop.litzsim");
    fs::write(&file, bytes).unwrap();
    let root = dir.0.join("runs/buck");
    for _ in 0..10 {
        dir.run(&["step-response", "buck.litzsim"], true);
    }
    let listed = without_comparison(dir.run(&["runs", "buck.litzsim"], true));
    let user = listed["runs"].as_array().unwrap();
    assert_eq!(user.len(), 10);
    let hashes = || {
        user.iter()
            .map(|r| {
                let path = root
                    .join(r["runId"].as_str().unwrap())
                    .join("result.litzwave");
                Sha256::digest(fs::read(path).unwrap())
            })
            .collect::<Vec<_>>()
    };
    let original = hashes();
    let sequence = fs::read(root.join("run-sequence.json")).unwrap();
    let preserved = || {
        assert_eq!(dir.run(&["runs", "."], true), listed);
        assert_eq!(hashes(), original);
        assert_eq!(fs::read(root.join("run-sequence.json")).unwrap(), sequence);
        for entry in fs::read_dir(&root)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_dir())
        {
            let name = entry.file_name().into_string().unwrap();
            assert!(
                name == "map-sweeps" || user.iter().any(|r| r["runId"] == name),
                "{name}"
            );
        }
    };
    let map = |settings: Value, ok| {
        fs::write(dir.0.join("q.json"), settings.to_string()).unwrap();
        dir.run(
            &[
                "tuning-map",
                "buck.litzsim",
                "--block",
                "PI",
                "--request",
                "q.json",
            ],
            ok,
        )
    };
    let invalid = json!({"sweep":{"from_Hz":500,"to_Hz":100}});
    assert_eq!(map(invalid.clone(), false)["error"]["code"], "invalidGrid");
    preserved();
    let failed = map(json!({"step":{"duration_s":0.0005}}), false);
    assert_eq!(failed["error"]["code"], "unsettledBaseline");
    assert!(failed["before"]["runId"].is_null());
    preserved();
    let narrow = map(json!({"sweep":{"from_Hz":380,"to_Hz":680},"jobs":4}), true);
    assert_eq!(narrow["pointsCompleted"], 21);
    assert_eq!(narrow["phaseMargins_deg"], json!([45., 60., 75.]));
    let hz = narrow["frequencies_Hz"].as_array().unwrap();
    assert_eq!(hz.len(), 3);
    assert!(
        hz.windows(2)
            .all(|w| w[0].as_f64().unwrap() < w[1].as_f64().unwrap())
    );
    let rows = narrow["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 9);
    for row in rows {
        assert_eq!(row["status"], "completed");
        assert!(row["runId"].is_null() && row["runDirectory"].is_null());
        assert!(row["averages"].is_array() && row["samples"].is_array());
    }
    preserved();
    let manual = map(
        json!({"sweepId":narrow["sweepId"],"frequencies_Hz":[420,460,500],"phaseMargins_deg":[45,60,75]}),
        true,
    );
    assert_eq!(manual["frequencies_Hz"], json!([420., 460., 500.]));
    // At 420 Hz the directly measured lower bound for nonnegative
    // Kp is 49.06 degrees. Sparse interpolation used to admit 45.
    let cells = manual["rows"].as_array().unwrap();
    assert_eq!(cells.len(), 9);
    for cell in cells {
        let goal = &cell["goal"];
        if goal["frequency_Hz"] == 420. && goal["phaseMargin_deg"] == 45. {
            assert_eq!(cell["status"], "unavailable");
            let error = &cell["error"];
            assert_eq!(error["reason"], "phaseMarginOutOfRange");
            assert!((error["phaseMarginRange_deg"]["min"].as_f64().unwrap() - 49.06).abs() < 0.5);
        } else {
            assert_eq!(cell["status"], "completed");
            assert_eq!(cell["summary"]["basis"], "estimated");
        }
    }
    assert_eq!(manual["before"]["reused"], true);
    preserved();

    let doc: Value = serde_json::from_slice(bytes).unwrap();
    let (mut serve, mut input, mut output) = dir.serve();
    let mut request = |v: Value| -> Value {
        writeln!(input, "{v}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let mut start = json!({"op":"tuningMapStart","file":file,"document":doc,
        "expectedRevision":narrow["baseRevision"],"blockId":"PI"});
    for bad in [
        invalid,
        json!({"sweep":{"points":1,"from_Hz":100,"to_Hz":200}}),
        json!({"sweep":{"to_Hz":5000}}),
        json!({"sweep":{"peak":0}}),
        json!({"sweep":{"points":0}}),
        json!({"step":{"channel":"unknown"}}),
        json!({"step":{"tolerance":0}}),
        json!({"step":{"start_s":0.0001}}),
        json!({"step":{"stimulus":{"id":"unknown"}}}),
    ] {
        start["settings"] = bad;
        let err = request(start.clone());
        assert_eq!(err["ok"], false, "{err}");
        assert!(err.get("mapId").is_none());
    }
    preserved();
    // Keep a sweep point running until stop, and a baseline until EOF.
    for stage in ["sweep", "baseline"] {
        start["settings"] = if stage == "sweep" {
            json!({"sweep":{"peak":0.05,"from_Hz":20},"jobs":1})
        } else {
            json!({"step":{"duration_s":1.}})
        };
        let job = request(start.clone());
        assert_eq!(job["ok"], true, "{job}");
        let status = json!({"op":"tuningMapStatus","mapId":job["mapId"]});
        let deadline = std::time::Instant::now() + SOLVER_WAIT_TIMEOUT;
        loop {
            let state = request(status.clone());
            assert_eq!(state["done"], false);
            assert!(std::time::Instant::now() < deadline);
            if stage == "sweep"
                && state["stage"] == stage
                && state["pointsCompleted"].as_u64().unwrap() > 0
            {
                assert_eq!(state["pointsTotal"], 21);
                break;
            }
            if stage == "baseline"
                && state["stage"] == stage
                && fs::read_dir(&root)
                    .unwrap()
                    .flatten()
                    .filter(|e| e.file_name().to_string_lossy().starts_with(".map-"))
                    .any(|e| {
                        fs::read_dir(e.path()).unwrap().flatten().any(|run| {
                            run.path()
                                .join("result.pending")
                                .metadata()
                                .is_ok_and(|m| m.len() > 1024)
                        })
                    })
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if stage == "sweep" {
            assert_eq!(
                request(json!({"op":"tuningMapStop","mapId":job["mapId"]}))["ok"],
                true
            );
            loop {
                let state = request(status.clone());
                if state["done"] == true {
                    assert_eq!(state["state"], "canceled");
                    break;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            preserved();
        }
    }
    drop(input);
    assert!(serve.wait().unwrap().success());
    preserved();
}

#[test]
fn run_list_tells_what_each_run_changed_and_keeps_names_beside_the_run() {
    use std::fs;
    let folder = TestDirectory::new("history");
    let filename = "éя.litzsim";
    let root = folder.0.join("runs/éя");
    let source: Value =
        serde_json::from_slice(include_bytes!("../../../tests/fixtures/v24/rc.litzsim")).unwrap();
    let write = |version: i32, resistance: f64| {
        let mut circuit = source.clone();
        circuit["version"] = json!(version);
        circuit["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(resistance);
        fs::write(folder.0.join(filename), circuit.to_string()).unwrap();
        circuit
    };
    let start = || {
        let started = folder.run(&["start", filename], true);
        let path = started["runDirectory"].as_str().unwrap();
        terminal(&folder, path, "completed");
        let path = PathBuf::from(path);
        (path.file_name().unwrap().to_str().unwrap().to_owned(), path)
    };
    let list = || {
        folder.run(&["runs", filename], true)["runs"]
            .as_array()
            .unwrap()
            .clone()
    };
    let resistance = |from: f64, to: f64| json!([{"kind":"parameter","id":"R1","key":"resistance_ohm","from":from,"to":to}]);

    // Older releases wrote the snapshot they hashed for the status.
    let as_written_by = |version: i32, path: &Path| {
        let mut circuit = source.clone();
        circuit["version"] = json!(version);
        let snapshot = path.join("circuit.litzsim");
        fs::write(&snapshot, circuit.to_string()).unwrap();
        let opened = folder.run(&["inspect", snapshot.to_str().unwrap(), "--json"], true);
        let mut status: Value =
            serde_json::from_slice(&fs::read(path.join("status.json")).unwrap()).unwrap();
        status["revision"] = opened["diskRevision"].clone();
        fs::write(path.join("status.json"), status.to_string()).unwrap();
    };

    let v24 = write(24, 1000.0);
    let (first, first_dir) = start();
    write(17, 1000.0);
    let (second, second_dir) = start();
    // Exercise both the recorded and the inferred previous run across
    // a non-ASCII case change on case-insensitive file systems.
    if folder.0.join("runs/ÉЯ").is_dir() {
        fs::rename(folder.0.join(filename), folder.0.join("ÉЯ.litzsim")).unwrap();
    }
    let (third, third_dir) = {
        write(26, 2000.0);
        start()
    };
    as_written_by(25, &first_dir);
    as_written_by(17, &second_dir);
    let runs = list();
    assert_eq!(runs[2]["previous"], json!({"relation":"first"}));
    assert_eq!(
        runs[1]["previous"],
        json!({"relation":"immediate","runId":first,"changes":[]})
    );
    assert_eq!(
        runs[0]["previous"],
        json!({"relation":"immediate","runId":second,"changes":resistance(1000.0, 2000.0)})
    );

    // The saved file, and a working copy that is not saved.
    write(26, 3000.0);
    let compared = folder.run(&["runs", filename, "--current"], true);
    assert_eq!(
        compared["runs"],
        json!({
            &first: {"changes":resistance(1000.0, 3000.0)},
            &second: {"changes":resistance(1000.0, 3000.0)},
            &third: {"changes":resistance(2000.0, 3000.0)},
        })
    );
    let (mut child, mut input, mut output) = folder.serve();
    let mut ask = |request: Value| -> Value {
        writeln!(input, "{request}").unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    let file = folder.0.join(filename);
    let mut draft = v24.clone();
    draft["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(2000);
    let compared = ask(json!({"op":"compareRuns","file":file,"document":draft}));
    assert_eq!(compared["runs"][&third], json!({"changes":[]}));

    // Folder scans reuse the comparison's channel paths only for unchanged bytes.
    let listing = json!({"op":"runs","directory":folder.0});
    let original = ask(listing.clone());
    let channels = &original["runs"][0]["channels"];
    assert_eq!(channels[0]["partPath"], "VC");
    assert!(original["runs"][1]["channels"][0].get("partPath").is_none());
    let snapshot = third_dir.join("circuit.litzsim");
    let saved = fs::read(&snapshot).unwrap();
    fs::write(&snapshot, b"{").unwrap();
    let damaged = ask(listing.clone());
    assert!(damaged["runs"][0]["channels"][0].get("partPath").is_none());
    fs::write(&snapshot, saved).unwrap();
    assert_eq!(ask(listing), original);

    // A name is not a pin, and leaves the status file alone.
    let status = fs::read(second_dir.join("status.json")).unwrap();
    let name = |name: &str, ok| folder.run(&["name", second_dir.to_str().unwrap(), name], ok);
    assert_eq!(name("  R 1k 기준 ", true)["name"], "R 1k 기준");
    assert_eq!(
        name(&"가".repeat(101), false)["error"]["code"],
        "invalidRequest"
    );
    assert_eq!(name("두\n줄", false)["error"]["code"], "invalidRequest");
    assert_eq!(fs::read(second_dir.join("status.json")).unwrap(), status);
    // A write that stopped midway leaves a stray file and the old name.
    fs::write(second_dir.join("label.json.1.0.tmp"), "{\"na").unwrap();
    let runs = ask(json!({"op":"runs","file":file}))["runs"].clone();
    assert_eq!(runs[1]["name"], "R 1k 기준");
    assert_eq!(runs[1]["pinned"], false);
    assert!(runs[0].get("name").is_none());
    let bytes: u64 = fs::read_dir(&second_dir)
        .unwrap()
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum();
    assert_eq!(runs[1]["sizeBytes"], bytes);
    fs::write(second_dir.join("label.json"), "").unwrap();
    assert!(list()[1].get("name").is_none());
    name("다시", true);
    assert_eq!(name("", true)["name"], Value::Null);
    assert!(!second_dir.join("label.json").exists());
    name("이름", true);

    // A damaged snapshot affects its own row and the one compared with it.
    fs::write(second_dir.join("circuit.litzsim"), "{").unwrap();
    let runs = list();
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[1]["previous"]["unavailable"], "snapshot");
    assert_eq!(runs[0]["previous"]["unavailable"], "previousSnapshot");
    assert_eq!(
        folder.run(&["runs", filename, "--current"], true)["runs"][&second],
        json!({"unavailable":"snapshot"})
    );

    // The run before was removed: the older one left is not a substitute.
    folder.run(&["delete", second_dir.to_str().unwrap()], true);
    let runs = ask(json!({"op":"runs","file":file}))["runs"].clone();
    assert_eq!(
        runs[0]["previous"],
        json!({"relation":"immediate","runId":second,"unavailable":"removed"})
    );
    drop(input);
    assert!(child.wait().unwrap().success());

    // Runs from before admissions recorded the run before them.
    for path in [&first_dir, &third_dir] {
        let mut status: Value =
            serde_json::from_slice(&fs::read(path.join("status.json")).unwrap()).unwrap();
        status.as_object_mut().unwrap().remove("previous");
        fs::write(path.join("status.json"), status.to_string()).unwrap();
    }
    let sequence = root.join("run-sequence.json");
    let mut state: Value = serde_json::from_slice(&fs::read(&sequence).unwrap()).unwrap();
    for key in ["last_runs", "complete"] {
        state.as_object_mut().unwrap().remove(key);
    }
    fs::write(&sequence, state.to_string()).unwrap();
    let (_, fourth_dir) = start();
    let (_, _) = start();
    let runs = list();
    let relations: Vec<_> = runs
        .iter()
        .map(|run| run["previous"]["relation"].as_str().unwrap())
        .collect();
    assert_eq!(
        relations,
        ["immediate", "remaining", "remaining", "unknown"]
    );
    assert_eq!(runs[1]["previous"]["runId"], third);
    // Folder listings, polled by the start screen, do not compare.
    let all = folder.run(&["runs", "."], true);
    assert!(all["runs"][0].get("previous").is_none());
    assert!(fourth_dir.is_dir());
}

#[test]
fn run_list_leaves_out_only_the_damaged_side_record() {
    use std::fs;
    let folder = TestDirectory::new("history-damage");
    let file = folder.0.join("rc.litzsim");
    let mut circuit: Value =
        serde_json::from_slice(include_bytes!("../../../tests/fixtures/v25/rc.litzsim")).unwrap();
    let mut start = |resistance: f64| {
        circuit["version"] = json!(26);
        circuit["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(resistance);
        fs::write(&file, circuit.to_string()).unwrap();
        let started = folder.run(&["start", "rc.litzsim"], true);
        let path = started["runDirectory"].as_str().unwrap();
        terminal(&folder, path, "completed");
        PathBuf::from(path)
    };
    let list = || folder.run(&["runs", "rc.litzsim"], true)["runs"].clone();
    let edit = |path: PathBuf, change: &dyn Fn(&mut Value)| {
        let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        change(&mut record);
        fs::write(path, record.to_string()).unwrap();
    };
    start(500.0);
    let second = start(1000.0);

    let set = json!({"op":"setParameter","id":"R1","key":"resistance_ohm","value":1000});
    let valid = json!({"caseId":"r","operations":[set]});
    fs::write(second.join("case.json"), valid.to_string()).unwrap();
    let expected = list();
    assert_eq!(
        expected[0]["case"],
        json!({"kind":"batch","caseId":"r","operations":[set]})
    );
    for case in [
        json!(null),
        json!([]),
        json!({"operations":null}),
        json!({"caseId":"r"}),
        json!({"operations":{"0":set}}),
        json!({"operations":"setParameter"}),
        json!({"operations":[null]}),
        json!({"operations":[set, null]}),
        json!({"operations":[{"op":"setParameter","id":"R1","value":1}]}),
        json!({"operations":[{"op":"setParameter","id":"R1","key":"resistance_ohm"}]}),
        json!({"operations":[{"op":"setVariable","name":7,"value":1}]}),
        json!({"operations":[{"in":3,"op":"setVariable","name":"R","value":1}]}),
        json!({"operations":[{"name":"R","value":1}]}),
        json!({"operations":[{"op":"setParameter","id":"R1","key":"resistance_ohm","value":{"toString":null}}]}),
        json!({"operations":[{"op":"setParameter","id":"R1","key":"resistance_ohm","value":[1]}]}),
        json!({"operations":[{"op":"setParameter","id":"TF","key":"numerator","value":[{"toString":null}]}]}),
        json!({"operations":[{"op":"setParameter","id":"ZOH","key":"soc","value":{"mode":"pwm","pwm":{"toString":null},"position":0}}]}),
        json!({"operations":[{"op":"setVariable","name":"R","value":null}]}),
        json!({"operations":[{"op":"setSimulation","key":"stopTime_s","value":"1u"}]}),
        json!({"operations":[{"op":"setSimulation","key":"timeStep_s","value":[]}]}),
        json!({"operations":[set, {"op":"setSimulation","key":"later","value":1}]}),
        json!({"injection":null}),
        json!({"injection":{"frequency_Hz":"1k"}}),
        json!({"stimulus":{}, "operations":[null]}),
    ] {
        fs::write(second.join("case.json"), case.to_string()).unwrap();
        let mut wanted = expected.clone();
        wanted[0].as_object_mut().unwrap().remove("case");
        wanted[0]["sizeBytes"] = list()[0]["sizeBytes"].clone();
        assert_eq!(list(), wanted, "{case}");
    }
    // Only the fields that were checked are passed on.
    let extra = json!({"op":"setParameter","id":"R1","key":"resistance_ohm","value":1000,
        "name":{"toString":null}, "later":{}});
    let clock = json!({"in":"Loop","op":"setParameter","id":"ZOH","key":"soc",
        "value":{"mode":"fixed","frequency_Hz":10000,"phase_deg":0}});
    let numbers = json!({"op":"setParameter","id":"TF","key":"numerator","value":["Kp",1]});
    let interval = json!({"op":"setSimulation","key":"timeStep_s","value":"1u"});
    let record = json!({"operations":[extra, clock, numbers, interval, {"op":"delete","id":"R2"}]});
    fs::write(second.join("case.json"), record.to_string()).unwrap();
    assert_eq!(
        list()[0]["case"],
        json!({"kind":"batch","caseId":null,"operations":[set, clock, numbers, interval]})
    );
    // A step response names the definition once for all of its operations.
    let gain = json!({"op":"setParameter","id":"PI","key":"ki","value":62.5});
    let mut scoped = gain.clone();
    scoped["in"] = json!("Loop");
    for (definition, wanted) in [(json!("Loop"), &scoped), (Value::Null, &gain)] {
        let record = json!({"stimulus":{},"in":definition,"operations":[gain, clock]});
        fs::write(second.join("case.json"), record.to_string()).unwrap();
        assert_eq!(list()[0]["case"]["operations"], json!([wanted, clock]));
    }
    // Other records name it on each operation.
    let record = json!({"in":"Loop","operations":[gain]});
    fs::write(second.join("case.json"), record.to_string()).unwrap();
    assert_eq!(list()[0]["case"]["operations"], json!([gain]));
    fs::remove_file(second.join("case.json")).unwrap();

    for label in [
        json!(null),
        json!({"name":null}),
        json!({"name":["a"]}),
        json!({"name":""}),
        json!({"name":"두\n줄"}),
    ] {
        fs::write(second.join("label.json"), label.to_string()).unwrap();
        assert!(list()[0].get("name").is_none(), "{label}");
    }
    fs::remove_file(second.join("label.json")).unwrap();

    // Without a usable record the run counts as one from before it was kept.
    let recorded = list()[0]["previous"].clone();
    assert_eq!(recorded["relation"], "immediate");
    let own = second.file_name().unwrap().to_str().unwrap();
    for previous in [
        json!(null),
        json!(5),
        json!([null]),
        json!({"runId":5}),
        json!({"runId":"../rc"}),
        json!({"runId":own}),
    ] {
        edit(second.join("status.json"), &|status| {
            status["previous"] = previous.clone();
        });
        let mut wanted = recorded.clone();
        wanted["relation"] = json!("remaining");
        assert_eq!(list()[0]["previous"], wanted, "{previous}");
    }

    // The screens read the failure as text and format the start time as a date.
    edit(second.join("status.json"), &|status| {
        status["startedAt"] = json!(1e300);
        status["error"] = json!({"code":"invalidCircuit","message":"m","hint":7,
            "targetId":{"toString":null},"relatedIds":[null],"expected":{"min":1}});
    });
    let run = list()[0].clone();
    assert_eq!(run["startedAt"], 8.64e15);
    assert_eq!(
        run["error"],
        json!({"code":"invalidCircuit","message":"m","expected":{"min":1}})
    );
    edit(second.join("status.json"), &|status| {
        status["error"] = json!("m")
    });
    assert!(list()[0].get("error").is_none());
}

#[test]
fn run_list_does_not_compare_a_snapshot_the_run_did_not_solve() {
    use std::fs;
    let folder = TestDirectory::new("history-foreign");
    let file = folder.0.join("rc.litzsim");
    let mut circuit: Value =
        serde_json::from_slice(include_bytes!("../../../tests/fixtures/v25/rc.litzsim")).unwrap();
    circuit["version"] = json!(26);
    let mut start = |resistance: f64| {
        circuit["parts"]["R1"]["parameters"]["resistance_ohm"] = json!(resistance);
        fs::write(&file, circuit.to_string()).unwrap();
        let started = folder.run(&["start", "rc.litzsim"], true);
        let path = started["runDirectory"].as_str().unwrap();
        terminal(&folder, path, "completed");
        PathBuf::from(path)
    };
    let first = start(500.0);
    start(1000.0);
    let current = || folder.run(&["runs", "rc.litzsim", "--current"], true)["runs"].clone();
    let name = first.file_name().unwrap().to_str().unwrap();
    assert_eq!(current()[name]["changes"][0]["from"], json!(500.0));
    // The circuit of the other run, as written now and in the version before.
    for version in [26, 25] {
        let mut other: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        other["version"] = json!(version);
        fs::write(first.join("circuit.litzsim"), other.to_string()).unwrap();
        assert_eq!(
            current()[name],
            json!({"unavailable":"snapshot"}),
            "v{version}"
        );
        let runs = folder.run(&["runs", "rc.litzsim"], true)["runs"].clone();
        assert_eq!(runs[1]["previous"]["relation"], "first");
        assert_eq!(runs[0]["previous"]["unavailable"], "previousSnapshot");
    }
}

/// Only the angle wrap that nothing locates keeps the former values. An old run
/// without the field is unknown, which an empty list must not stand for.
#[test]
fn runs_name_the_channels_that_keep_former_values() {
    use std::fs;
    let folder = TestDirectory::new("recording");
    let mut circuit: Value =
        serde_json::from_str(include_str!("../../../examples/trig-control.litzsim")).unwrap();
    circuit["parts"]["R"] = json!({"type":"resistor","parameters":{"resistance_ohm":1}});
    circuit["parts"]["V"] = json!({"type":"dc","parameters":{"voltage_V":1}});
    circuit["parts"]["G"] = json!({"type":"ground","parameters":{}});
    circuit["nets"]["p"] = json!(["V.p", "R.p"]);
    circuit["nets"]["n"] = json!(["V.n", "R.n", "G.ref"]);
    circuit["layout"] = json!({});
    let write = |circuit: &Value| {
        fs::write(folder.0.join("trig.litzsim"), circuit.to_string()).unwrap();
    };
    let start = || {
        let started = folder.run(&["start", "trig.litzsim"], true);
        started["runDirectory"].as_str().unwrap().to_owned()
    };
    let kept = json!({"convention":"leftRight","keptChannels":["ATAN21_out"]});

    write(&circuit);
    let direct = folder.run(&["run", "trig.litzsim", "trig.litzwave"], true);
    assert_eq!(direct["recording"], kept);
    let path = start();
    let status = terminal(&folder, &path, "completed");
    assert_eq!(status["recording"], kept);
    assert_eq!(status["build"], direct["build"]);
    // Both branches resume after the wrap, which only their common part holds.
    let list = json!({
        "version":1, "commonUntil_s":0.8,
        "targets":{"r":{"op":"setParameter","id":"R","key":"resistance_ohm"}},
        "cases":[{"caseId":"a","values":{"r":1}},{"caseId":"b","values":{"r":2}}],
        "measures":[{"id":"y","channel":"ATAN21_out","stat":"average","from_s":0.9,"to_s":1}]
    });
    fs::write(folder.0.join("cases.json"), list.to_string()).unwrap();
    let table = folder.run(
        &[
            "batch",
            "trig.litzsim",
            "--cases",
            "cases.json",
            "--jobs",
            "2",
        ],
        true,
    );
    for row in table["rows"].as_array().unwrap() {
        let path = row["runDirectory"].as_str().unwrap();
        assert_eq!(folder.run(&["status", path], true)["recording"], kept);
    }

    let file = PathBuf::from(&path).join("status.json");
    let mut old: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("recording");
    fs::write(&file, old.to_string()).unwrap();
    let old = folder.run(&["status", &path], true);
    assert!(old.get("recording").is_none(), "{old}");

    // A stopped run names them for the part that it leaves.
    circuit["simulation"]["stopTime_s"] = json!(1e9);
    circuit["parts"]["RAMP1"]["parameters"]["finalValue"] = json!(1e12);
    write(&circuit);
    let path = start();
    let deadline = std::time::Instant::now() + SOLVER_WAIT_TIMEOUT;
    loop {
        let running = folder.run(&["status", &path], true);
        if running["writtenTime"].as_f64().is_some_and(|t| t > 1.) {
            assert_eq!(running["recording"], kept);
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{running}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    folder.run(&["stop", &path], true);
    assert_eq!(terminal(&folder, &path, "canceled")["recording"], kept);

    circuit["parts"].as_object_mut().unwrap().remove("ATAN21");
    for pins in circuit["nets"].as_object_mut().unwrap().values_mut() {
        let pins = pins.as_array_mut().unwrap();
        pins.retain(|pin| !pin.as_str().unwrap().starts_with("ATAN21."));
    }
    circuit["simulation"]["stopTime_s"] = json!(1);
    write(&circuit);
    let located = folder.run(&["run", "trig.litzsim", "located.litzwave"], true);
    assert_eq!(located["recording"]["keptChannels"], json!([]));
}

#[test]
fn runs_keep_the_blocks_held_at_a_limit_until_completion_or_stop() {
    use std::fs;
    let folder = TestDirectory::new("limits");
    // 4.5 V cannot reach the 5 V reference, so the duty command stays above 1.
    let write = |voltage: f64, stop: f64| {
        let example = include_bytes!("../../../examples/buck-dual-loop.litzsim");
        let mut circuit: Value = serde_json::from_slice(example).unwrap();
        circuit["parts"]["V1"]["parameters"]["voltage_V"] = json!(voltage);
        for id in ["PI_I", "PI_V"] {
            circuit["parts"][id]["parameters"]["min"] = json!("-inf");
            circuit["parts"][id]["parameters"]["max"] = json!("inf");
        }
        circuit["simulation"]["stopTime_s"] = json!(stop);
        circuit["simulation"]["outputStep_s"] = json!(1e-4);
        fs::write(folder.0.join("buck.litzsim"), circuit.to_string()).unwrap();
    };
    let start = || {
        let started = folder.run(&["start", "buck.litzsim"], true);
        started["runDirectory"].as_str().unwrap().to_owned()
    };

    write(12.0, 0.004);
    let path = start();
    let none = terminal(&folder, &path, "completed");
    assert_eq!(none["limits"]["blocks"], json!([]), "{none}");

    write(4.5, 0.004);
    let direct = folder.run(&["run", "buck.litzsim", "buck.litzwave"], true);
    let path = start();
    let status = terminal(&folder, &path, "completed");
    assert_eq!(status["limits"], direct["limits"]);
    let block = &status["limits"]["blocks"][0];
    assert_eq!(block["partId"], "PWM");
    assert_eq!(block["quantity"], "duty");
    assert_eq!(block["untilEnd"]["count"], 1);
    assert_eq!(block["last_s"], status["limits"]["end_s"]);

    // Values on disk: only what cannot be read is left out, and the run stays readable.
    let file = PathBuf::from(&path).join("status.json");
    let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let with = |limits: Value| {
        let mut changed = saved.clone();
        changed["limits"] = limits;
        fs::write(&file, changed.to_string()).unwrap();
        folder.run(&["status", &path], true)
    };
    let mut damaged = saved["limits"].clone();
    let mut backwards = block.clone();
    backwards["first_s"] = json!(1.0);
    damaged["blocks"] = json!([5, backwards, block, {"partId": "PI_V"}]);
    assert_eq!(with(damaged)["limits"], status["limits"]);
    // An empty list would say that no block was limited.
    let unreadable_blocks = json!({"end_s": 0.004, "blocks": [{"partId": "PWM"}]});
    for unreadable in [
        json!(5),
        json!({"end_s": "x", "blocks": []}),
        unreadable_blocks,
        Value::Null,
    ] {
        let read = with(unreadable);
        assert_eq!(read["state"], "completed");
        assert!(read.get("limits").is_none(), "{read}");
    }

    write(4.5, 1000.0);
    let path = start();
    let deadline = std::time::Instant::now() + SOLVER_WAIT_TIMEOUT;
    loop {
        let running = folder.run(&["status", &path], true);
        assert!(running.get("limits").is_none(), "{running}");
        if running["simulatedTime"].as_f64().unwrap() > 0.004 {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "{running}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    folder.run(&["stop", &path], true);
    let canceled = terminal(&folder, &path, "canceled");
    let stopped = &canceled["limits"];
    assert_eq!(stopped["blocks"][0]["partId"], "PWM", "{canceled}");
    assert_eq!(stopped["blocks"][0]["last_s"], stopped["end_s"]);
    assert!(stopped["end_s"].as_f64() >= canceled["writtenTime"].as_f64());
    assert!(!PathBuf::from(&path).join("limits.pending").exists());
}

#[test]
fn periodic_event_limit_preserves_inspection_and_editing() {
    let folder = TestDirectory::new("periodic-guidance");
    let file = "buck.litzsim";
    let mut buck: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/solver/buck.litzsim")).unwrap();
    buck["simulation"]["stopTime_s"] = json!(1e6);
    std::fs::write(folder.0.join(file), buck.to_string()).unwrap();
    let inspect = || {
        folder.run(
            &["inspect", file, "--json", "--only", "revision,stepGuidance"],
            true,
        )
    };
    let before = inspect();
    assert_eq!(before["stepGuidance"]["frequency_Hz"], 10000.);
    assert_eq!(before["stepGuidance"]["recommendedStep_s"], 5e-6);
    let ops = json!([{"op":"setParameter","id":"PWM","key":"duty","value":0.4}]);
    std::fs::write(folder.0.join("ops.json"), ops.to_string()).unwrap();
    let edited = folder.run(
        &[
            "apply",
            file,
            "--expect",
            before["revision"].as_str().unwrap(),
            "--ops",
            "ops.json",
        ],
        true,
    );
    let layout = folder.run(&["layout", file, "--json"], true);
    for result in [&edited["layout"], &layout] {
        assert_eq!(result["resolvedParameters"]["PWM"]["duty"], 0.4);
        assert_eq!(result["resolvedParameters"]["PWM"]["frequency_Hz"], 10000.);
    }
    assert_eq!(inspect()["stepGuidance"], before["stepGuidance"]);
}

#[test]
fn periodic_event_limit_checks_each_batch_case_and_sweep_point() {
    let folder = TestDirectory::new("periodic-points");
    std::fs::write(
        folder.0.join("obc.litzsim"),
        include_bytes!("../../../examples/obc-fast.litzsim"),
    )
    .unwrap();
    let cases = json!({"version":1,"simulation":{"stopTime_s":4e-6},
        "targets":{"f":{"op":"setParameter","id":"X1","key":"f_grid"}},
        "cases":[{"caseId":"first","values":{"f":50}},{"caseId":"excess","values":{"f":1e30}},{"caseId":"last","values":{"f":60}}],
        "measures":[{"id":"avg","channel":"X1/Grid_V","stat":"average","from_s":0,"to_s":4e-6}]});
    std::fs::write(folder.0.join("cases.json"), cases.to_string()).unwrap();
    let batch = folder.run(
        &[
            "batch",
            "obc.litzsim",
            "--cases",
            "cases.json",
            "--jobs",
            "1",
        ],
        false,
    );
    let rows = &batch["rows"];
    assert_eq!(rows[0]["status"], "completed");
    assert_eq!(rows[1]["error"]["reason"], "periodicEventLimitExceeded");
    assert_eq!(rows[1]["error"]["actual"]["acSweep"], false);
    assert_eq!(rows[2]["status"], "completed");

    std::fs::write(
        folder.0.join("buck.litzsim"),
        include_bytes!("../../../examples/buck-ac-sweep.litzsim"),
    )
    .unwrap();
    let sweep = folder.run(
        &[
            "ac-sweep",
            "buck.litzsim",
            "--inject",
            "INJ",
            "--loop",
            "--from-hz",
            "1e-5",
            "--to-hz",
            "100",
            "--points",
            "2",
            "--jobs",
            "1",
        ],
        true,
    );
    assert_eq!(sweep["state"], "failed");
    let error = &sweep["error"];
    assert_eq!(error["reason"], "periodicEventLimitExceeded");
    assert_eq!(error["actual"]["acSweep"], true);
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("raise the minimum sweep frequency")
    );
    assert_eq!(sweep["rows"], json!([]));
}

#[test]
fn first_solve_warning_identifies_the_switch_and_comparator() {
    let folder = TestDirectory::new("first-solve");
    let mut circuit: Value =
        serde_json::from_str(include_str!("../../../examples/obc-switch.litzsim")).unwrap();
    circuit["simulation"]["stopTime_s"] = json!(1e-5);
    std::fs::write(folder.0.join("startup.litzsim"), circuit.to_string()).unwrap();
    let result = folder.run(&["run", "startup.litzsim", "startup.litzwave"], true);
    let warning = &result["warnings"][0];
    assert_eq!(warning["code"], "temporaryDrive");
    for part in ["X1/FastL", "X1/FastHcmd"] {
        assert!(
            warning["partIds"]
                .as_array()
                .unwrap()
                .contains(&json!(part))
        );
        assert!(warning["message"].as_str().unwrap().contains(part));
    }
}
