//! Test-only #272 observer. Nothing from the prototype is returned to main.
use super::{
    commutation::Root,
    constitutive::Scalar,
    cutsets::bounds::{Bound, solve_enclosed},
    right_limit::instant::TrialTransfer,
    *,
};
use num_traits::ToPrimitive;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, time::Instant};

#[path = "../../tests/commutation_circuits/mod.rs"]
#[allow(dead_code)]
mod circuits;
#[allow(dead_code)]
const BUCK_PERIOD: f64 = 100e-6;
#[allow(dead_code)]
const BRIDGE_PERIOD: f64 = 1e-3;

type Key = (Vec<(u64, Node, Node)>, u64);
struct Filter {
    rows: Vec<Margin>,
    fixed: Vec<usize>,
    active: Vec<usize>,
}

struct Margin {
    start: Vec<Bound>,
    end: Vec<Bound>,
    curvature: Vec<Bound>,
}

#[derive(Default)]
struct Session {
    filters: HashMap<Key, Option<Filter>>,
    attempts: u64,
    passed: u64,
    unsupported: u64,
    unavailable: u64,
    build_ns: u128,
    total_ns: u128,
    trace: bool,
    debug: bool,
    refused: Vec<(f64, f64)>,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

fn box_(lo: f64, hi: f64) -> Bound {
    Bound {
        value: lo + (hi - lo) * 0.5,
        lo,
        hi,
    }
}

fn q(x: f64) -> num_rational::BigRational {
    num_rational::BigRational::from_float(x).expect("finite coordinate")
}

fn exact_box(exact: &num_rational::BigRational) -> Option<Bound> {
    let x = exact.to_f64()?;
    if !x.is_finite() {
        return None;
    }
    let rational = q(x);
    Some(box_(
        if rational > *exact { x.next_down() } else { x },
        if rational < *exact { x.next_up() } else { x },
    ))
}

fn dot(a: &[Bound], b: &[Bound]) -> Bound {
    a.iter()
        .zip(b)
        .fold(Bound::raw(0.), |s, (&a, &b)| s + a * b)
}

impl Filter {
    fn new(ds: &[Device], size: usize, end: Bound) -> Option<Self> {
        let original = TrialTransfer::build(ds, size)?;
        let storage: Vec<_> = ds
            .iter()
            .enumerate()
            .filter_map(|(i, d)| d.storage().map(|_| i))
            .collect();
        let mut devices = ds.to_vec();
        let (mut active, mut fixed) = (Vec::new(), Vec::new());
        let mut coordinate = 1;
        for (j, &i) in storage.iter().enumerate() {
            if original.fixed_zero.contains(&(j + 1)) {
                if !matches!(ds[i].storage()?.variable, Variable::Current) {
                    return None;
                }
                // KCL fixes i=0. With i0=0 the positive trapezoidal row
                // supplies v=-L*slope0, even for a tiny rounded slope.
                // Use the sine RHS input slot as a constant voltage coordinate.
                devices[i].kind = Kind::Sine(1., 0.);
                fixed.push((i, coordinate));
                coordinate += 2;
            } else {
                active.push((i, coordinate));
                coordinate += 1;
            }
        }
        let transfer = if fixed.is_empty() {
            original
        } else {
            TrialTransfer::build(&devices, size)?
        };
        if !transfer.fixed_zero.is_empty() {
            return None;
        }
        let coordinates: Vec<_> = active.iter().map(|&(_, c)| c).collect();
        let m = coordinates.len();
        let width = 1 + 2 * m + fixed.len();
        let zero = Bound::raw(0.);
        let half = Bound::raw(0.5);
        let one = Bound::raw(1.);
        let coeff = |form: &[(usize, Bound)], k| {
            form.iter()
                .find(|&&(j, _)| j == k)
                .map_or(zero, |&(_, x)| x)
        };
        let make_system = |t: Bound| {
            coordinates
                .iter()
                .enumerate()
                .map(|(i, _)| {
                    coordinates
                        .iter()
                        .enumerate()
                        .map(|(j, &c)| {
                            Bound::raw(if i == j { 1. } else { 0. })
                                + -(t * half * coeff(&transfer.slope_bounds[i], c))
                        })
                        .chain([zero])
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        let a: Vec<_> = transfer
            .slope_bounds
            .iter()
            .map(|slope| {
                coordinates
                    .iter()
                    .map(|&c| coeff(slope, c))
                    .collect::<Vec<_>>()
            })
            .collect();
        let span = box_(0., end.hi);
        let whole = make_system(span);
        let terminal = make_system(end);
        let solve = |mut matrix: Vec<Vec<Bound>>, rhs: &[Bound]| {
            for (r, &b) in matrix.iter_mut().zip(rhs) {
                r[m] = b;
            }
            match m {
                0 => Some(vec![]),
                1 => Some(vec![rhs[0] / matrix[0][0]]),
                2 => {
                    let (a, b) = (matrix[0][0], matrix[0][1]);
                    let (c, d) = (matrix[1][0], matrix[1][1]);
                    let determinant = a * d + -(b * c);
                    if determinant.lo <= 0. && determinant.hi >= 0. {
                        return None;
                    }
                    Some(vec![
                        (rhs[0] * d + -(b * rhs[1])) / determinant,
                        (a * rhs[1] + -(rhs[0] * c)) / determinant,
                    ])
                }
                _ => solve_enclosed(matrix),
            }
        };
        let mut rows: Vec<_> = transfer
            .margin_bounds
            .iter()
            .map(|_| Margin {
                start: vec![],
                end: vec![],
                curvature: vec![],
            })
            .collect();
        // Linear in [1, z0, slope0, held winding voltage].
        // Enclose each second derivative coefficient over the full interval.
        for k in 0..width {
            let start: Vec<_> = (0..m)
                .map(|i| if k == i + 1 { one } else { zero })
                .collect();
            let forcing_column = if k == 0 {
                Some(0)
            } else if k > 2 * m {
                Some(fixed[k - 2 * m - 1].1)
            } else {
                None
            };
            let f: Vec<_> = transfer
                .slope_bounds
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    forcing_column.map_or(zero, |j| coeff(f, j))
                        + if k == m + i + 1 { one } else { zero }
                })
                .collect();
            let rhs = |t: Bound| {
                start
                    .iter()
                    .zip(&f)
                    .map(|(&s, &v)| s + t * half * v)
                    .collect::<Vec<_>>()
            };
            let end_state = solve(terminal.clone(), &rhs(end))?;
            let z = solve(whole.clone(), &rhs(span))?;
            let first_rhs: Vec<_> = a
                .iter()
                .zip(&f)
                .map(|(a, &f)| (dot(a, &z) + f) * half)
                .collect();
            let first = solve(whole.clone(), &first_rhs)?;
            let second_rhs: Vec<_> = a.iter().map(|a| dot(a, &first)).collect();
            let second = solve(whole.clone(), &second_rhs)?;
            for (row, margin) in rows.iter_mut().zip(&transfer.margin_bounds) {
                let g: Vec<_> = coordinates.iter().map(|&c| coeff(margin, c)).collect();
                let c = forcing_column.map_or(zero, |j| coeff(margin, j));
                row.start.push(c + dot(&g, &start));
                row.end.push(c + dot(&g, &end_state));
                row.curvature.push(dot(&g, &second));
            }
        }
        Some(Self {
            rows,
            fixed: fixed.into_iter().map(|(i, _)| i).collect(),
            active: active.into_iter().map(|(i, _)| i).collect(),
        })
    }

    fn passes(&self, ds: &[Device], h: Bound, origin: Option<&Root>) -> Option<bool> {
        let state = |d: &Device| match (origin, &d.winding_history) {
            (Some(root), _) => exact_box(&root.storage(d)?),
            (_, Some(history)) => exact_box(&history.current),
            _ => Some(Bound::raw(d.storage()?.state)),
        };
        let slope = |d: &Device| match &d.winding_history {
            Some(history) => exact_box(history.slope.as_ref()?),
            None => Some(Bound::raw(d.storage()?.slope?)),
        };
        for &i in &self.fixed {
            let x = state(&ds[i])?;
            if x.lo != 0. || x.hi != 0. {
                return None;
            }
        }
        let mut z = vec![Bound::raw(1.)];
        for &i in &self.active {
            z.push(state(&ds[i])?);
        }
        for &i in &self.active {
            z.push(slope(&ds[i])?);
        }
        for &i in &self.fixed {
            z.push(-Bound::raw(ds[i].storage()?.scale) * slope(&ds[i])?);
        }
        Some(self.rows.iter().all(|row| {
            let a = dot(&row.start, &z);
            let b = dot(&row.end, &z);
            let m2 = dot(&row.curvature, &z).hi;
            a.lo.is_finite()
                && b.lo.is_finite()
                && m2.is_finite()
                && (Bound::raw(a.lo.min(b.lo))
                    + -(h * h * Bound::raw(0.125) * Bound::raw(m2.max(0.))))
                .lo > 0.
        }))
    }
}

pub(super) fn observe_step(
    ds: &[Device],
    size: usize,
    start: f64,
    end: f64,
    origin: Option<&Root>,
) {
    SESSION.with_borrow_mut(|slot| {
        let Some(session) = slot else {
            return;
        };
        let sample = Sample::step(end, start);
        let h = origin
            .map_or(sample, |root| root.relative_remainder(sample))
            .h;
        if h <= 0. {
            return;
        }
        let began = Instant::now();
        session.attempts += 1;
        // Align duration keys while keeping the actual interval enclosed
        // (including the subtraction of represented clock times).
        const MASK: u64 = (1 << 28) - 1;
        let bucket = h.to_bits() & !MASK;
        let span = box_(
            f64::from_bits(bucket).next_down(),
            f64::from_bits(bucket | MASK).next_up(),
        );
        let actual = box_(h.next_down(), h.next_up());
        let passed = if ds.iter().any(|d| matches!(d.kind, Kind::Sine(..))) {
            None
        } else {
            let key = (
                ds.iter()
                    .filter_map(|d| d.mode_coefficient().map(|c| (c, d.p, d.n)))
                    .collect(),
                bucket,
            );
            let entry = session.filters.entry(key).or_insert_with(|| {
                let building = Instant::now();
                let filter = Filter::new(ds, size, span);
                session.build_ns += building.elapsed().as_nanos();
                if session.debug {
                    let modes: Vec<_> = ds
                        .iter()
                        .filter_map(|d| d.mode_coefficient().map(|c| (d.id, c)))
                        .collect();
                    println!(
                        "BCACHE,{start:.17e},{h:.17e},{},{modes:?}",
                        filter.is_some()
                    );
                }
                filter
            });
            session.unavailable += u64::from(entry.is_none());
            entry
                .as_ref()
                .and_then(|filter| filter.passes(ds, actual, origin))
        };
        session.passed += u64::from(passed == Some(true));
        session.unsupported += u64::from(passed.is_none());
        session.total_ns += began.elapsed().as_nanos();
        if session.trace {
            if passed != Some(true) {
                session.refused.push((start, end));
            }
            println!("BSTEP,{start:.17e},{end:.17e},{passed:?}");
        }
    });
}

fn example(contents: &str, stop: f64) -> Value {
    let mut input: Value = serde_json::from_str(contents).unwrap();
    input["simulation"]["stopTime_s"] = json!(stop);
    input
}

fn coarse_boost() -> Value {
    let mut d = example(
        include_str!("../../../../examples/boost-dcm.litzsim"),
        50e-6,
    );
    for id in ["Q1", "PWM"] {
        d["parts"].as_object_mut().unwrap().remove(id);
        d["layout"].as_object_mut().unwrap().remove(id);
    }
    d["nets"].as_object_mut().unwrap().remove("gate");
    d["nets"]["sw"]
        .as_array_mut()
        .unwrap()
        .retain(|v| v != "Q1.d");
    d["nets"]["ground"]
        .as_array_mut()
        .unwrap()
        .retain(|v| v != "Q1.s");
    d["parts"]["L1"]["parameters"]["initialCurrent_A"] = json!(0.1);
    d["parts"]["C1"]["parameters"]["capacitance_F"] = json!(1e-6);
    d["parts"]["C1"]["parameters"]["initialVoltage_V"] = json!(50.);
    d["parts"]["D1"]["record"] = json!({"voltage":true,"current":true});
    d["simulation"]["timeStep_s"] = json!(50e-6);
    d
}

#[test]
#[ignore = "experimental solver instrumentation"]
fn mode_model_falsification() {
    let name = std::env::var("LITZSIM_SPIKE_CASE").expect("set LITZSIM_SPIKE_CASE");
    let a = matches!(
        name.as_str(),
        "clamp" | "half-wave" | "bridge-boost" | "interleaved"
    );
    let input = match name.as_str() {
        "clamp" => example(include_str!("../../tests/dependent-clamp.litzsim"), 5e-3),
        "half-wave" => {
            let mut d = half_wave(0.);
            d["simulation"]["stopTime_s"] = json!(0.2);
            d
        }
        "bridge-boost" => {
            let mut d = bridge_boost();
            d["simulation"]["stopTime_s"] = json!(0.01);
            d
        }
        "interleaved" => circuits::interleaved_buck(2, 0.0004),
        "buck" => example(include_str!("../../../../examples/buck.litzsim"), 0.02),
        "coarse" => coarse_boost(),
        _ => panic!("unknown spike case"),
    };
    let doc = Document::from_bytes(&serde_json::to_vec(&input).unwrap()).unwrap();
    super::commutation::REPLAY_ENABLED.set(a);
    if !a {
        SESSION.set(Some(Session {
            trace: name == "coarse",
            debug: std::env::var_os("LITZSIM_SPIKE_DEBUG").is_some(),
            ..Default::default()
        }));
    }
    let timer = Instant::now();
    let (wave, warnings, _, audit) =
        simulate_kernel(&doc, IntegrationMethod::Trapezoidal, true, |_| false).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let audit = audit.unwrap();
    println!(
        "RUN,{name},{},{},{},{},{:?}",
        audit.commutation.natural_events,
        audit.commutation.changed_branches,
        audit.commutation.unresolved_intervals.len(),
        audit.commutation.unverified_endpoints,
        timer.elapsed()
    );
    if let Some(s) = SESSION.take() {
        println!(
            "B,{name},{},{},{},{},{},{},{}",
            s.attempts,
            s.passed,
            s.unsupported,
            s.filters.len(),
            s.total_ns,
            s.build_ns,
            s.unavailable,
        );
        if name == "coarse" && std::env::var_os("LITZSIM_SPIKE_EXPECT_EXITS").is_some() {
            assert_eq!(audit.commutation.natural_events, 2);
            assert_eq!(audit.commutation.changed_branches, 2);
            assert!(audit.commutation.unresolved_intervals.is_empty());
            let channel = |name| wave.channels().iter().position(|c| c.name == name).unwrap();
            let (v, i) = (channel("D1_V"), channel("D1_A"));
            let mut rows = wave.rows();
            assert!(rows.next().unwrap()[i] > 0.);
            let opening = rows.find(|r| r[v] < 0. && r[i] == 0.).unwrap()[0];
            let closure = rows.find(|r| r[v] == 0.).unwrap()[0];
            for time in [opening, closure] {
                assert!(s.refused.iter().any(|&(a, b)| a < time && time < b));
            }
            println!("BEXITS,{opening:.17e},{closure:.17e}");
        }
    }
    if name == "coarse" {
        for row in wave.rows() {
            println!("WAVE,{row:?}");
        }
        println!(
            "CHANNELS,{:?}",
            wave.channels()
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>()
        );
    }
}

fn half_wave(esr: f64) -> Value {
    json!({"version":5,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":10e-3},
        "parts":{"G":{"type":"ground","parameters":{}},
        "S":{"type":"sine","parameters":{"frequency_Hz":50,"amplitude_V":325}},
        "D":{"type":"diode","parameters":{},"record":{"current":true,"voltage":true}},
        "C":{"type":"capacitor","parameters":{"capacitance_F":0.00047,"initialVoltage_V":0,"esr_ohm":esr}},
        "R":{"type":"resistor","parameters":{"resistance_ohm":100}}},
        "nets":{"gnd":["G.ref","S.n","R.n","C.n"],"source":["S.p","D.a"],"load":["D.k","C.p","R.p"]}})
}

fn bridge_boost() -> Value {
    json!({"version":5,"layout":{},"simulation":{"timeStep_s":1e-6,"stopTime_s":1e-3},
        "parts":{"GND":{"type":"ground","parameters":{}},
        "VAC":{"type":"sine","parameters":{"amplitude_V":100,"frequency_Hz":50}},
        "D1":{"type":"diode","parameters":{}},"D2":{"type":"diode","parameters":{}},
        "D3":{"type":"diode","parameters":{}},"D4":{"type":"diode","parameters":{}},
        "LB":{"type":"inductor","parameters":{"inductance_H":0.001,"initialCurrent_A":0},
            "record":{"current":true}},
        "QB":{"type":"nmos","parameters":{}},
        "DB":{"type":"diode","parameters":{},"record":{"voltage":true,"current":true}},
        "CO":{"type":"capacitor","parameters":{"capacitance_F":0.0001,"initialVoltage_V":100,"esr_ohm":0}},
        "RO":{"type":"resistor","parameters":{"resistance_ohm":200.0}},
        "PWM":{"type":"pwm","parameters":{"frequency_Hz":20000.0,"duty":0.5}}},
        "nets":{"acl":["VAC.p","D1.a","D3.k"],"acn":["VAC.n","D2.a","D4.k"],
            "rp":["D1.k","D2.k","LB.p"],"sw":["LB.n","QB.d","DB.a"],
            "out":["DB.k","CO.p","RO.p"],
            "neg":["D3.a","D4.a","QB.s","CO.n","RO.n","GND.ref"],"gate":["PWM.out","QB.g"]}})
}
