use super::*;
use consistent::Failure::*;

// Inject a negative conductance directly into the copy to exercise numerical
// failure paths outside the validated product circuit domain.
#[test]
fn singular_matrix_and_repeated_modes_are_not_solutions() {
    let resistor = |r| Device {
        id: "R",
        p: Some(0),
        n: None,
        branch: None,
        kind: Kind::Resistance {
            ohms: r,
            input: None,
        },
        record: Record::default(),
        series_resistance: 0.,
        driven: false,
        conducting: false,
    };
    assert_eq!(
        consistent::solve(&[resistor(1.), resistor(-1.)], 1, &[], &[]).unwrap_err(),
        Singular
    );
    // -v + iD + 1 = 0: off has positive voltage, on has negative current.
    let diode = Device {
        id: "D",
        kind: Kind::Diode(0.),
        branch: Some(1),
        ..resistor(1.)
    };
    let source = Device {
        id: "I",
        kind: Kind::SignalSource {
            voltage: false,
            input: 0,
            gain: 1.,
            ramp: CommandRamp::default(),
        },
        branch: Some(2),
        ..resistor(1.)
    };
    let cmd = consistent::Command {
        value: 1.,
        slope: 0.,
    };
    assert_eq!(
        consistent::solve(&[resistor(-1.), diode, source], 3, &[], &[(2, cmd)]).unwrap_err(),
        ModeCycle
    );
}

#[test]
fn expression_slope_reaches_the_voltage_loop() {
    let c = json!({"version":34,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":1e-6},
        "parts":{"G":{"type":"ground","parameters":{}},
          "U":{"type":"constant","parameters":{"value":2}},
          "M":{"type":"mathFunction","parameters":{"inputCount":1,"expression":"x1*sin(3*t)/4"}},
          "V":{"type":"signalVoltage","parameters":{},"record":{"current":true}},
          "C":{"type":"capacitor","parameters":{"capacitance_F":1e-6,"esr_ohm":0,"initialVoltage_V":0}}},
        "nets":{"a":["U.out","M.in1"],"b":["M.out","V.in"],"p":["V.p","C.p"],"g":["V.n","C.n","G.ref"]}});
    let (_, events) = run(c);
    near(events[0].current("C"), 1.5e-6, 1e-9);
}

#[test]
fn threshold_uses_outgoing_slope_and_rejects_missing_commands() {
    let device = |kind, branch| Device {
        id: if branch == 1 { "V" } else { "D" },
        p: Some(0),
        n: None,
        branch: Some(branch),
        kind,
        record: Record::default(),
        series_resistance: 0.,
        driven: false,
        conducting: false,
    };
    for sign in [-1., 1.] {
        let mut devices = [
            device(Kind::Sine(sign, 1., 0.), 1),
            device(Kind::Diode(0.), 2),
        ];
        devices[1].conducting = sign < 0.;
        let commands = consistent::commands(&devices, 0., None).unwrap();
        let result = consistent::solve(&devices, 3, &[], &commands).unwrap();
        assert_eq!(result.modes, [(false, sign > 0.)]);
        assert_eq!(devices[1].conducting, sign < 0.);
        assert_eq!(
            consistent::solve(&devices, 3, &[], &[]).unwrap_err(),
            UnsupportedCommand
        );
    }
    let bad = device(Kind::Dc(f64::NAN), 1);
    assert_eq!(
        consistent::commands(&[bad], 0., None).unwrap_err(),
        NonFinite
    );
}

#[test]
fn signal_slope_or_forced_jump() {
    for voltage in [true, false] {
        for step in [false, true] {
            let source = if voltage {
                "signalVoltage"
            } else {
                "signalCurrent"
            };
            let storage = if voltage {
                json!({"type":"capacitor","parameters":{"esr_ohm":0,"capacitance_F":1e-6,"initialVoltage_V":0}})
            } else {
                json!({"type":"inductor","parameters":{"inductance_H":1e-3,"initialCurrent_A":0}})
            };
            let command = if step {
                json!({"type":"step","parameters":{"before":0,"after":1,"stepTime_s":1e-6}})
            } else {
                json!({"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":500,"finalValue":1}})
            };
            let c = json!({"version":34,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":2e-6},
                "parts":{"G":{"type":"ground","parameters":{}},"U":command,"X":storage,
                    "S":{"type":source,"parameters":{"gain":2},"record":{"current":true,"voltage":true}}},
                "nets":{"u":["U.out","S.in"],"p":["S.p","X.p"],"g":["S.n","X.n","G.ref"]}});
            let (wave, events) = run(c);
            let edge = events
                .iter()
                .find(|e| e.time == if step { 1e-6 } else { 0. })
                .unwrap();
            let k = edge.branch("S");
            let cmd = edge
                .commands
                .as_ref()
                .unwrap()
                .iter()
                .find(|(i, _)| *i == k)
                .unwrap()
                .1;
            assert_eq!(cmd.value, if step { 2. } else { 0. });
            assert_eq!(cmd.slope, if step { 0. } else { 1000. });
            let row = wave.rows().rfind(|r| r[0] == edge.time).unwrap();
            eprintln!("signal voltage={voltage} step={step} row={row:?}");
            if step {
                assert_eq!(
                    edge.parallel.as_ref().unwrap_err(),
                    if voltage {
                        &ForcedVoltageJump
                    } else {
                        &ForcedCurrentJump
                    }
                );
            } else {
                let solution = edge.parallel.as_ref().unwrap();
                if voltage {
                    assert_eq!(solution.loops, 1);
                    near(edge.current("X"), 1e-3, 1e-9);
                } else {
                    assert_eq!(solution.cuts, 1);
                    near(solution.x[0], -1., 1e-9);
                }
            }
        }
    }
}

#[test]
fn series_inductors_share_voltage_or_reject_inconsistent_currents() {
    for initial in [0., 1.] {
        let c = json!({"version":34,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":1e-6},
            "parts":{"G":{"type":"ground","parameters":{}},
                "V":{"type":"dc","parameters":{"voltage_V":12}},
                "L1":{"type":"inductor","parameters":{"inductance_H":1e-3,"initialCurrent_A":initial},"record":{"voltage":true}},
                "L2":{"type":"inductor","parameters":{"inductance_H":3e-3,"initialCurrent_A":0},"record":{"voltage":true}}},
            "nets":{"a":["V.p","L1.p"],"b":["L1.n","L2.p"],"g":["V.n","L2.n","G.ref"]}});
        let (wave, events) = run(c);
        let edge = &events[0];
        eprintln!("series {initial} old={:?}", wave.rows().next().unwrap());
        if initial == 0. {
            let s = edge.parallel.as_ref().unwrap();
            assert_eq!(s.cuts, 1);
            near(s.x[0] - s.x[1], 3., 1e-9);
            near(s.x[1], 9., 1e-9);
            near(edge.current("L1"), 0., 1e-9);
        } else {
            assert_eq!(edge.parallel.as_ref().unwrap_err(), &CurrentConflict);
        }
    }
}

// These ideal-source loops and cutsets have no product waveform. Exercise
// the copy directly, without going through validation or the BE fallback.
#[test]
fn contradictory_and_underdetermined_sources() {
    for voltage in [true, false] {
        for delta in [0., 1.] {
            let devices = [1, 2].map(|k| Device {
                id: if k == 1 { "a" } else { "b" },
                p: Some(0),
                n: None,
                branch: Some(k),
                kind: Kind::SignalSource {
                    input: 0,
                    gain: 1.,
                    voltage,
                    ramp: CommandRamp::default(),
                },
                record: Record::default(),
                series_resistance: 0.,
                driven: false,
                conducting: false,
            });
            let cmds = [
                (
                    1,
                    consistent::Command {
                        value: 0.,
                        slope: 0.,
                    },
                ),
                (
                    2,
                    consistent::Command {
                        value: delta,
                        slope: 0.,
                    },
                ),
            ];
            let failure = consistent::solve(&devices, 3, &[], &cmds).unwrap_err();
            assert_eq!(
                failure,
                match (voltage, delta == 0.) {
                    (true, true) => CirculatingCurrent,
                    (true, false) => VoltageConflict,
                    (false, true) => FloatingVoltage,
                    (false, false) => CurrentConflict,
                }
            );
        }
    }
}
