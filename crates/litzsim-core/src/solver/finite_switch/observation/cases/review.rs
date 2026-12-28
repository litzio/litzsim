use super::*;

#[test]
fn winding_currents_follow_the_turns_ratios() {
    for grounded in [false, true] {
        for r in [0.1, 0.3, 1. / 3., std::f64::consts::SQRT_2] {
            for third in [false, true] {
                let mut c = json!({"version":36,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":1e-6},
                    "parts":{"G":{"type":"ground","parameters":{}},
                    "V":{"type":"dc","parameters":{"voltage_V":100}},
                    "RI":{"type":"resistor","parameters":{"resistance_ohm":10}},
                    "T":{"type":"idealTransformer","parameters":{"turnsRatio":r}},
                    "CP":{"type":"capacitor","parameters":{"capacitance_F":1e-9,"esr_ohm":0,"initialVoltage_V":0},"record":{"current":true}},
                    "R":{"type":"resistor","parameters":{"resistance_ohm":10}}},
                    "nets":{"v":["V.p","RI.p"],"a":["RI.n","T.p1","CP.p"],"s":["T.p2","CS.p","R.p"],
                    "c":["CP.n","T.n1","T.n2","CS.n","R.n"]}});
                c["parts"]["CS"] = c["parts"]["CP"].clone();
                let mut common = vec![];
                if grounded {
                    common.extend(["V.n", "G.ref"]);
                } else {
                    c["parts"]["RS"] =
                        json!({"type":"resistor","parameters":{"resistance_ohm":0.01}});
                    c["nets"]["g"] = json!(["RS.n", "V.n", "G.ref"]);
                    common.push("RS.p");
                }
                // A second ideal two-port shares the primary. This realizes
                // three winding voltages without adding a new device type.
                let k = std::f64::consts::PI;
                if third {
                    c["parts"]["U"] =
                        json!({"type":"idealTransformer","parameters":{"turnsRatio":k}});
                    c["parts"]["CT"] = c["parts"]["CP"].clone();
                    c["nets"]["a"].as_array_mut().unwrap().push(json!("U.p1"));
                    c["nets"]["t"] = json!(["U.p2", "CT.p"]);
                    common.extend(["CT.n", "U.n1", "U.n2"]);
                }
                c["nets"]["c"]
                    .as_array_mut()
                    .unwrap()
                    .extend(common.into_iter().map(Value::from));
                let (wave, events) = run(c);
                let edge = &events[0];
                let sol = edge.parallel.as_ref().unwrap();
                // Reflect each capacitance to the primary. This check is
                // independent of which rows the rank test differentiated.
                let input = 100. / if grounded { 10. } else { 10.01 };
                let cp = input / (1. + 1. / (r * r) + if third { 1. / (k * k) } else { 0. });
                let row = wave.rows().next().unwrap();
                let old = [row[column(&wave, "CP_A")], row[column(&wave, "CS_A")]];
                let ip = edge.current("CP");
                let is = edge.current("CS");
                eprintln!(
                    "turns {r} grounded={grounded} third={third} old={old:?} expected={cp} current mismatch={}",
                    ip - r * is
                );
                near(ip, cp, 1e-9_f64.max(cp.abs() * 1e-8));
                near(is, cp / r, 1e-9_f64.max((cp / r).abs() * 1e-8));
                if third {
                    near(
                        edge.current("CT"),
                        cp / k,
                        1e-9_f64.max((cp / k).abs() * 1e-8),
                    );
                }
                assert_eq!(sol.loops, 1 + usize::from(third));
                if !grounded && !third {
                    integrals::transformer(edge, r);
                }
            }
        }
    }
}

pub(super) fn driven(h: f64) -> Value {
    json!({"version":36,"layout":{},"simulation":{"timeStep_s":h,"stopTime_s":0.004801},
        "parts":{"G":{"type":"ground","parameters":{}},
        "U":{"type":"ramp","parameters":{"startTime_s":0,"slope_per_s":10000,"finalValue":48}},
        "V":{"type":"signalVoltage","parameters":{},"record":{"current":true}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":1e-4,"esr_ohm":0,"initialVoltage_V":0},"record":{"current":true}},
        "Q":{"type":"nmos","parameters":{}},
        "P":{"type":"pwm","parameters":{"frequency_Hz":10000,"duty":0.5}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":10}}},
        "nets":{"v":["V.p","C.p","R.p"],"d":["R.n","Q.d"],"p":["P.out","Q.g"],"u":["U.out","V.in"],"g":["V.n","C.n","Q.s","G.ref"]}})
}

#[test]
fn ramp_end_at_pwm_edge() {
    for h in [40e-9, 1e-6, 2e-6] {
        let (wave, events) = run(driven(h));
        let e = events
            .iter()
            .find(|e| same_clock_time(e.time, 0.0048))
            .unwrap();
        let old = wave.rows().rfind(|r| r[0] == e.time).unwrap()[column(&wave, "C_A")];
        eprintln!("step {h} old={old} command {:?}", e.commands);
        assert_eq!(e.commands.as_ref().unwrap()[0].1.slope, 0.);
        near(e.current("C"), 0., 1e-9);
        integrals::plateau(e, h);
    }
}

fn device(id: &'static str, k: usize, kind: Kind) -> Device<'static> {
    Device {
        id,
        p: Some(0),
        n: None,
        branch: Some(k),
        kind,
        record: Record::default(),
        series_resistance: 0.,
        driven: false,
        conducting: false,
    }
}

// Exercise the right command even when there is no electrical switch
// at the corner. Feed the same held inputs as the accepted boundary.
fn command(c: &Value, time: f64, ramp: CommandRamp) -> consistent::Command {
    let doc = Document::from_bytes(&serde_json::to_vec(c).unwrap()).unwrap();
    let doc = doc.numeric();
    let graph = Control::compile(doc, &doc.circuit().connections(), &BTreeMap::new())
        .unwrap()
        .unwrap();
    let v = device(
        "V",
        1,
        Kind::SignalSource {
            input: graph.power_input("V"),
            gain: 1.,
            voltage: true,
            ramp,
        },
    );
    consistent::commands(&[v], time, Some(&graph)).unwrap()[0].1
}

#[test]
fn corners_take_the_outgoing_slope() {
    let mut c = driven(1e-6);
    for sign in [1., -1.] {
        c["parts"]["U"]["parameters"] =
            json!({"startTime_s":0.001,"slope_per_s":sign*10000.,"finalValue":sign*30.});
        let slope = |c: &Value, t| command(c, t, CommandRamp::default()).slope;
        for (at, expected) in [(0.001_f64, sign * 10000.), (0.004, 0.)] {
            for t in [at.next_down(), at, at.next_up()] {
                assert_eq!(slope(&c, t), expected);
            }
        }
        c["parts"]["LIM"] = json!({"type":"limiter","parameters":{"min":if sign>0.{10.}else{-20.},"max":if sign>0.{20.}else{-10.}}});
        c["nets"]["u"] = json!(["U.out", "LIM.in"]);
        c["nets"]["out"] = json!(["LIM.out", "V.in"]);
        for (at, expected) in [(0.002_f64, sign * 10000.), (0.003, 0.)] {
            for t in [at.next_down(), at, at.next_up()] {
                assert_eq!(slope(&c, t), expected);
            }
        }
        c = driven(1e-6);
    }
    c["parts"]["U"] = json!({"type":"step","parameters":{"before":0,"after":2,"stepTime_s":0.002}});
    for t in [0.002_f64.next_down(), 0.002, 0.002_f64.next_up()] {
        let cmd = command(&c, t, CommandRamp::default());
        assert_eq!((cmd.value, cmd.slope), (2., 0.));
    }
}

#[test]
fn held_command_reaches_the_next_grid_line() {
    let mut c = driven(1e-6);
    c["parts"]["U"] = json!({"type":"constant","parameters":{"value":6}});
    let ramp = CommandRamp {
        remaining: 4.,
        start: 0.001,
        end: 0.003,
    };
    let cmd = command(&c, 0.002, ramp);
    near(cmd.value, 4., 1e-12);
    near(cmd.slope, 2000., 1e-9);
    assert_eq!(command(&c, 0.003_f64.next_down(), ramp).slope, 0.);
}

#[test]
fn park_angular_velocity_drives_the_source() {
    let mut c = driven(1e-6);
    c["parts"]["A"] = json!({"type":"constant","parameters":{"value":0}});
    c["parts"]["B"] = json!({"type":"constant","parameters":{"value":2}});
    c["parts"]["PARK"] = json!({"type":"alphaBetaToDq","parameters":{"alignment":"cos"}});
    c["nets"]["a"] = json!(["A.out", "PARK.alpha"]);
    c["nets"]["b"] = json!(["B.out", "PARK.beta"]);
    c["nets"]["u"] = json!(["U.out", "PARK.theta"]);
    c["nets"]["out"] = json!(["PARK.d", "V.in"]);
    near(command(&c, 0., CommandRamp::default()).slope, 20000., 1e-9);
}

#[test]
fn divisor_rate_changes_the_quotient() {
    for math in [false, true] {
        let mut c = driven(1e-6);
        c["parts"]["A"] = json!({"type":"constant","parameters":{"value":8}});
        c["parts"]["D"] = if math {
            json!({"type":"mathFunction","parameters":{"inputCount":2,"expression":"x1/x2"}})
        } else {
            json!({"type":"multiply","parameters":{"inputs":"*/","iconShape":"rectangular"}})
        };
        c["nets"]["a"] = json!(["A.out", "D.in1"]);
        c["nets"]["u"] = json!(["U.out", "D.in2"]);
        c["nets"]["out"] = json!(["D.out", "V.in"]);
        // d(8/u)/dt at u=2 and u'=10000.
        near(
            command(&c, 0.0002, CommandRamp::default()).slope,
            -20000.,
            1e-9,
        );
    }
}

#[test]
fn series_drop_is_excluded_from_inductor_rate() {
    let mut l = device(
        "L",
        1,
        Kind::Storage(Storage::new(Variable::Current, 0.001, 2.)),
    );
    l.series_resistance = 3.;
    let i = device(
        "I",
        2,
        Kind::SignalSource {
            input: 0,
            gain: 1.,
            voltage: false,
            ramp: CommandRamp::default(),
        },
    );
    let cmd = consistent::Command {
        value: -2.,
        slope: -1000.,
    };
    let s = consistent::solve(&[l, i], 3, &[], &[(2, cmd)]).unwrap();
    near(s.x[0], 7., 1e-9); // R i + L di/dt = 6 + 1
    near(s.slope[1], 1000., 1e-9);
    let mut wrong = s.slope.clone();
    wrong[1] = 0.;
    assert_eq!(
        s.equations.check_slope(&s.x, &wrong),
        Err(consistent::Failure::Residual)
    );
}

#[test]
fn stored_conflict_precedes_source_jump_in_both_orders() {
    use consistent::Failure::*;
    for (other, expected) in [(3., VoltageConflict), (5., ForcedVoltageJump)] {
        for name in ["AV", "V"] {
            let cap = |v| Kind::Storage(Storage::new(Variable::Voltage, 1e-9, v));
            let mut parts = [
                device("C1", 1, cap(5.)),
                device("C2", 2, cap(other)),
                device(name, 3, Kind::Dc(4.)),
            ];
            parts.sort_by_key(|d| d.id);
            for (i, d) in parts.iter_mut().enumerate() {
                d.branch = Some(i + 1);
            }
            let commands = consistent::commands(&parts, 0., None).unwrap();
            assert_eq!(
                consistent::solve(&parts, 4, &[], &commands).unwrap_err(),
                expected
            );
        }
    }
}

#[test]
fn equal_parallel_sources_leave_a_free_current_even_with_a_capacitor() {
    for name in ["A", "Z"] {
        let mut parts = [
            device(
                name,
                1,
                Kind::Storage(Storage::new(Variable::Voltage, 1e-9, 5.)),
            ),
            device("V1", 2, Kind::Dc(5.)),
            device("V2", 3, Kind::Dc(5.)),
        ];
        parts.sort_by_key(|d| d.id);
        for (i, d) in parts.iter_mut().enumerate() {
            d.branch = Some(i + 1);
        }
        let commands = consistent::commands(&parts, 0., None).unwrap();
        assert_eq!(
            consistent::solve(&parts, 4, &[], &commands).unwrap_err(),
            consistent::Failure::CirculatingCurrent
        );
    }
}

#[test]
fn large_and_small_turns_ratios_ignore_node_and_capacitor_order() {
    for r in [200., 1. / 200.] {
        for [common, primary, secondary] in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            for [cp, cs] in [["C1", "C0"], ["C0", "C1"]] {
                let capacitor = json!({"type":"capacitor","parameters":{"capacitance_F":1e-9,"esr_ohm":0,"initialVoltage_V":0},"record":{"current":true}});
                let circuit = json!({"version":36,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":1e-6},
                    "parts":{"G":{"type":"ground","parameters":{}},
                        "V":{"type":"dc","parameters":{"voltage_V":100}},
                        "RI":{"type":"resistor","parameters":{"resistance_ohm":1}},
                        "RS":{"type":"resistor","parameters":{"resistance_ohm":0.01}},
                        "RL":{"type":"resistor","parameters":{"resistance_ohm":10}},
                        "T0":{"type":"idealTransformer","parameters":{"turnsRatio":r}},
                        "C0":capacitor,"C1":capacitor},
                    "nets":{(format!("n{common}")):["RL.n","RS.p","T0.n1","T0.n2","C0.n","C1.n"],
                        (format!("n{primary}")):["RI.n","T0.p1",format!("{cp}.p")],
                        (format!("n{secondary}")):["RL.p","T0.p2",format!("{cs}.p")],
                        "v":["V.p","RI.p"],"g":["RS.n","V.n","G.ref"]}});
                let (wave, events) = run(circuit);
                let e = &events[0];
                let ip = (100. / 1.01) / (1. + 1. / (r * r));
                let row = wave.rows().next().unwrap();
                for (id, want) in [(cp, ip), (cs, ip / r)] {
                    let old = row[column(&wave, &format!("{id}_A"))];
                    eprintln!(
                        "r={r} nodes={common}{primary}{secondary} {id} old={old} expected={want}"
                    );
                    near(e.current(id), want, 1e-9_f64.max(1e-8 * want.abs()));
                }
                assert_eq!(e.parallel.as_ref().unwrap().loops, 1);
            }
        }
    }
}
