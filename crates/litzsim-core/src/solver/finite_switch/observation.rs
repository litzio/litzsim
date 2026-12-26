//! Accepted electrical boundaries only. The reference run keeps the same
//! independent work counters and ordered event keys, without taking snapshots.
use super::*;
use serde_json::{Value, json};
use std::cell::RefCell;

mod cases;
mod consistent;
mod interval;
use interval::{Fixture, Pulse, Unsupported};

#[derive(Default)]
struct Trace {
    enabled: bool,
    retain: bool,
    fixture: Fixture,
    pending: Option<(f64, Pulse)>,
    solves: usize,
    factors: usize,
    order: Vec<Key>,
    attempts: Vec<Attempt>,
    transitions: Vec<Transition>,
    outcomes: BTreeMap<Result<(), consistent::Failure>, usize>,
}

#[derive(Debug, PartialEq)]
struct Key {
    time: u64,
    control: bool,
    natural: Option<usize>,
    crossings: Vec<(usize, bool)>,
    switched: bool,
    modes: Vec<(bool, bool)>,
}

struct Attempt {
    modes: Vec<(bool, bool)>,
    failure: Option<String>,
}

struct Transition {
    time: f64,
    pulse: Result<Pulse, Unsupported>,
    boundary_width: Option<f64>,
    integral: Option<(f64, interval::Integral)>,
    left: Side,
    right: Side,
    attempts: Vec<Attempt>,
    parallel: Result<consistent::Solution, consistent::Failure>,
    commands: Result<Vec<(usize, consistent::Command)>, consistent::Failure>,
    branches: Vec<(String, usize)>,
}

struct Side {
    // Keep device order: channel and separate body diode may share an id.
    storage: Vec<(String, f64)>,
    switches: Vec<String>,
    modes: Vec<(bool, bool)>,
    kcl: Vec<f64>,
    kvl: Vec<(String, f64)>,
}

fn switch(d: &Device) -> bool {
    matches!(
        d.kind,
        Kind::Nmos(_) | Kind::TimedSwitch(_) | Kind::Diode(_)
    )
}

fn modes(devices: &[Device]) -> Vec<(bool, bool)> {
    devices
        .iter()
        .filter(|d| switch(d))
        .map(|d| (d.driven, d.conducting))
        .collect()
}

fn side(devices: &[Device], x: &[f64], time: f64) -> Side {
    let mut kcl = vec![
        0.;
        devices
            .iter()
            .filter_map(|d| d.branch)
            .min()
            .unwrap_or(x.len())
    ];
    let mut kvl = vec![];
    let mut storage = vec![];
    for d in devices {
        let v = d.voltage(x);
        let i = match d.kind {
            Kind::Voltmeter => continue,
            Kind::Resistance { ohms, .. } => v / ohms,
            _ => x[d.branch()],
        };
        let mut inject = |p: Node, n: Node, i: f64| {
            if let Some(p) = p {
                kcl[p] += i;
            }
            if let Some(n) = n {
                kcl[n] -= i;
            }
        };
        inject(d.p, d.n, i);
        // Voltage constraints against the retained state, not the BE probe
        // state. A fallback can leave a large, real discrepancy here.
        let drop = match d.kind {
            Kind::Storage(s) => {
                storage.push((d.id.to_owned(), s.state));
                if s.variable == Variable::Current {
                    continue;
                }
                s.state + d.series_resistance * i
            }
            Kind::IdealTransformer { p2, n2, ratio } => {
                inject(p2, n2, -ratio * i);
                ratio * (node(x, p2) - node(x, n2))
            }
            Kind::Ammeter => 0.,
            Kind::Dc(u) => u + d.series_resistance * i,
            Kind::Sine(a, f, b) => sine_voltage(a, f, b, time) + d.series_resistance * i,
            Kind::Nmos(_) | Kind::TimedSwitch(_) | Kind::Diode(_) => {
                if d.is_open_switch() {
                    SWITCH_OFF_OHMS * i
                } else {
                    let r = if d.series_resistance > 0. {
                        d.series_resistance
                    } else {
                        SWITCH_ON_OHMS
                    };
                    let vf = match d.kind {
                        Kind::Diode(vf) if d.conducting => vf,
                        _ => 0.,
                    };
                    vf + r * i
                }
            }
            _ => continue,
        };
        kvl.push((d.id.to_owned(), v - drop));
    }
    Side {
        storage,
        switches: devices
            .iter()
            .filter(|d| switch(d))
            .map(|d| d.id.to_owned())
            .collect(),
        modes: modes(devices),
        kcl,
        kvl,
    }
}

thread_local! {
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}
fn record(f: impl FnOnce(&mut Trace)) {
    TRACE.with_borrow_mut(|slot| {
        if let Some(t) = slot {
            f(t)
        }
    });
}
pub(super) fn factor() {
    record(|t| t.factors += 1)
}
pub(super) fn solve() {
    record(|t| t.solves += 1)
}

pub(super) fn attempt(devices: &[Device], error: Option<&StageError>) {
    record(|t| {
        if t.enabled {
            let failure = error.map(|e| match e {
                StageError::Singular(column, _) => format!("singular column {column}"),
                StageError::NonFinite(time) => format!("nonfinite at {time}"),
                StageError::Input(e) => e.message.clone(),
            });
            t.attempts.push(Attempt {
                modes: modes(devices),
                failure,
            });
        }
    });
}

pub(super) fn before<'a>(e: &Electrical<'a>) -> Option<(Vec<Device<'a>>, Vec<f64>)> {
    TRACE.with_borrow_mut(|slot| {
        let t = slot.as_mut()?;
        // Discard trial probes from the preceding interval.
        t.attempts.clear();
        t.enabled.then(|| (e.devices.clone(), e.x.clone()))
    })
}

pub(super) fn after(
    events: &Events,
    before: Option<(Vec<Device>, Vec<f64>)>,
    e: &Electrical,
    switched: bool,
    control: Option<&Control>,
) {
    record(|t| {
        let time = events.time;
        // Close at the next accepted boundary, even when no row is saved.
        // A final transition never receives a fictitious interval.
        // A source corner can end a window without changing a switch.
        if let Some(edge) = t.transitions.last_mut()
            && edge.boundary_width.is_none()
        {
            edge.boundary_width = Some(time - edge.time);
        }
        if let Some((start, pulse)) = t.pending.take() {
            // Keep the actual horizon distinct from the short local test
            // window. The latter never claims the rest of a long step.
            let horizon = time - start;
            let width = horizon.min(20. * pulse.tau());
            let integral = pulse.integrate(0., width);
            if t.retain {
                let edge = t.transitions.last_mut().unwrap();
                assert_eq!(edge.boundary_width, Some(horizon));
                edge.integral = Some((width, integral));
            }
        }
        t.order.push(Key {
            time: time.to_bits(),
            control: events.boundary.closes(),
            natural: events.boundary.natural(),
            crossings: events
                .crossings
                .iter()
                .map(|c| (c.output, c.high))
                .collect(),
            switched,
            modes: if switched { modes(&e.devices) } else { vec![] },
        });
        if switched && let Some((mut devices, x)) = before {
            let left = side(&devices, &x, time);
            // Use new drives and commands but never a source-conflict
            // correction that the product has already applied on the right.
            for (d, right) in devices.iter_mut().zip(&e.devices) {
                if d.storage().is_none() {
                    d.clone_from(right);
                }
            }
            let commands = consistent::commands(&devices, time, control);
            let parallel = commands
                .as_ref()
                .map_err(|e| *e)
                .and_then(|cmd| consistent::solve(&devices, e.x.len(), &e.gauges, cmd));
            *t.outcomes
                .entry(parallel.as_ref().map(|_| ()).map_err(|e| *e))
                .or_default() += 1;
            let pulse = parallel
                .as_ref()
                .map_err(|&reason| Unsupported::Initialization(reason))
                .and_then(|s| t.fixture.project(&devices, time, &left, s));
            if let Ok(p) = pulse {
                t.pending = Some((time, p));
            }
            let transition = Transition {
                pulse,
                boundary_width: None,
                integral: None,
                time,
                left,
                parallel,
                commands,
                branches: devices
                    .iter()
                    .filter_map(|d| Some((d.id.to_owned(), d.branch?)))
                    .collect(),
                right: side(&e.devices, &e.x, time),
                attempts: std::mem::take(&mut t.attempts),
            };
            assert_eq!(
                transition.attempts.last().unwrap().modes,
                transition.right.modes
            );
            for side in [&transition.left, &transition.right] {
                assert!(side.kcl.iter().all(|r| r.is_finite()));
                assert!(side.kvl.iter().all(|(_, r)| r.is_finite()));
            }
            if t.retain {
                t.transitions.push(transition);
            }
        }
    })
}

fn paired(doc: &Document, retain: bool, fixture: Fixture) -> (Waveform, Vec<Transition>) {
    let run = |enabled| {
        TRACE.set(Some(Trace {
            enabled,
            fixture,
            retain,
            ..Trace::default()
        }));
        let result = simulate_with_limits(doc, &[], None, &mut None, |_| false);
        let trace = TRACE.take().unwrap();
        let (wave, warnings, _) = result.unwrap();
        (wave, warnings, trace)
    };
    let (a, wa, ta) = run(false);
    let (b, wb, tb) = run(true);
    assert_eq!(
        tb.outcomes.values().sum::<usize>(),
        ta.order.iter().filter(|k| k.switched).count()
    );
    if !retain {
        assert!(tb.outcomes.keys().all(Result::is_ok), "{:?}", tb.outcomes);
    } else if tb.outcomes.keys().any(Result::is_err) {
        eprintln!("parallel outcomes {:?}", tb.outcomes);
    }
    assert_eq!(wa, wb);
    assert_eq!((ta.solves, ta.factors), (tb.solves, tb.factors));
    assert_eq!(ta.order.len(), tb.order.len());
    for (x, y) in ta.order.iter().zip(&tb.order) {
        assert_eq!(x, y);
    }
    // LITZWV02 header payload, row count and every little-endian f64.
    assert_eq!(
        serde_json::to_vec(a.channels()).unwrap(),
        serde_json::to_vec(b.channels()).unwrap()
    );
    assert_eq!(a.row_count(), b.row_count());
    for (x, y) in a.rows().zip(b.rows()) {
        assert!(
            x.iter().zip(y).all(|(x, y)| x.to_bits() == y.to_bits()),
            "row at {}",
            x[0]
        );
    }
    (b, tb.transitions)
}

#[test]
fn observation_preserves_examples_and_fixtures() {
    fn visit(path: &std::path::Path) {
        for entry in std::fs::read_dir(path).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                visit(&p);
            } else if p.extension().is_some_and(|x| x == "litzsim") {
                let doc = Document::from_bytes(&std::fs::read(&p).unwrap()).unwrap();
                eprintln!("checking {}", p.file_name().unwrap().to_string_lossy());
                let fixture = if p.file_name().unwrap() == "obc-switch.litzsim" {
                    Fixture::Obc
                } else {
                    Fixture::Other
                };
                paired(&doc, false, fixture);
            }
        }
    }
    for dir in ["examples", "tests/fixtures/solver"] {
        visit(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(dir),
        );
    }
}
