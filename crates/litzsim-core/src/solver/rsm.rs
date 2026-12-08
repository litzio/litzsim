//! #427 fixed-PWM boost experiment. All trial and accepted rows use binary64.
use super::*;

const RON: f64 = 1e-5;

struct Rows {
    a: Vec<Vec<f64>>,
    b: Vec<f64>,
    lu: Vec<Vec<f64>>,
    x: Vec<f64>,
}

impl constitutive::Matrix for Rows {
    type Value = f64;

    fn add(&mut self, row: Node, col: Node, value: f64) {
        if let (Some(i), Some(j)) = (row, col) {
            self.a[i][j] += value;
        }
    }

    fn rhs(&mut self, row: usize, value: f64) {
        self.b[row] = value;
    }
}

impl Rows {
    fn new(size: usize) -> Self {
        Self {
            a: vec![vec![0.; size]; size],
            b: vec![0.; size],
            lu: vec![vec![0.; size]; size],
            x: vec![0.; size],
        }
    }

    fn solve(&mut self, devices: &[Device], sample: Sample, roff: f64) -> Result<(), Error> {
        use constitutive::Matrix;
        self.b.fill(0.);
        for row in &mut self.a {
            row.fill(0.);
        }
        for d in devices {
            if matches!(d.kind, Kind::Nmos(_) | Kind::Diode) {
                let k = Some(d.branch());
                self.add(d.p, k, 1.);
                self.add(d.n, k, -1.);
                let (voltage, current) = if d.driven || d.conducting {
                    (1., -RON)
                } else {
                    (-roff.recip(), 1.)
                };
                self.add(k, d.p, voltage);
                self.add(k, d.n, -voltage);
                self.add(k, k, current);
            } else {
                constitutive::assemble(self, d, sample);
            }
        }
        self.lu.clone_from(&self.a);
        self.x.copy_from_slice(&self.b);
        let factors = factor::Factors::build(&mut self.lu).map_err(|column| {
            failure(
                sample.time,
                devices,
                format!("Singular pivot column {column}"),
            )
        })?;
        factors.apply(&mut self.x);
        if self.x.iter().any(|x| !x.is_finite()) {
            return Err(failure(sample.time, devices, "Non-finite solve"));
        }
        Ok(())
    }

    fn audit(&self, audit: &mut Option<RsmAudit>, devices: &[Device], time: f64) {
        let Some(audit) = audit else { return };
        for (index, (row, &b)) in self.a.iter().zip(&self.b).enumerate() {
            let (ax, scale) =
                row.iter()
                    .zip(&self.x)
                    .fold((0., b.abs()), |(sum, scale), (a, x)| {
                        let term = a * x;
                        (sum + term, scale + term.abs())
                    });
            let eta = (ax - b).abs() / scale.max(1.);
            audit.evaluated_rows += 1;
            if eta >= audit.maximum.eta {
                audit.maximum = RowMaximum {
                    eta,
                    time_s: time,
                    index,
                    rhs: b,
                    coefficients: row.clone(),
                    solution: self.x.clone(),
                    mode: mode(devices),
                };
            }
        }
    }
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RsmAudit {
    evaluated_rows: usize,
    maximum: RowMaximum,
    forced_modes: usize,
    storage_overwrites: usize,
    events: Vec<Event>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct RowMaximum {
    eta: f64,
    time_s: f64,
    index: usize,
    rhs: f64,
    coefficients: Vec<f64>,
    solution: Vec<f64>,
    mode: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    time_s: f64,
    part: String,
    on: bool,
    pwm: bool,
    row: usize,
    left_voltage_v: Option<f64>,
    left_current_a: Option<f64>,
    right_voltage_v: f64,
    right_current_a: f64,
}

fn mode(devices: &[Device]) -> String {
    devices
        .iter()
        .filter_map(|d| {
            let state = match d.kind {
                Kind::Nmos(_) if d.driven => "gate",
                Kind::Nmos(_) | Kind::Diode if d.conducting => "diode",
                Kind::Nmos(_) | Kind::Diode => "off",
                _ => return None,
            };
            Some(format!("{}={state}", d.id))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn failure(time: f64, devices: &[Device], reason: impl std::fmt::Display) -> Error {
    Error::new(
        "rsmUnresolved",
        format!("{reason} at {time:.17e} s ({})", mode(devices)),
    )
}

fn margin(d: &Device, x: &[f64]) -> Option<f64> {
    let sign = switch_sign(d)?;
    Some(if d.conducting {
        sign * x[d.branch()]
    } else {
        -sign * d.voltage(x)
    })
}

fn update_history(devices: &mut [Device], x: &[f64], h: f64) {
    for d in devices {
        let Some(mut storage) = d.storage() else {
            continue;
        };
        let current = x[d.branch()];
        let slope = match storage.variable {
            Variable::Current => d.voltage(x),
            Variable::Voltage => current,
        } / storage.scale;
        if h > 0. {
            storage.state = match storage.variable {
                Variable::Current => current,
                Variable::Voltage => storage.state + (h * 0.5) * (storage.slope.unwrap() + slope),
            };
        }
        storage.slope = Some(slope);
        d.kind = Kind::Storage(storage);
    }
}

fn resolve_pwm(rows: &mut Rows, devices: &mut [Device], at: f64, roff: f64) -> Result<(), Error> {
    let passive: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| switch_sign(d).map(|_| i))
        .collect();
    let seed = passive
        .iter()
        .map(|&i| devices[i].conducting)
        .collect::<Vec<_>>();
    for mask in 0..1 << passive.len() {
        for (bit, &i) in passive.iter().enumerate() {
            devices[i].conducting = seed[bit] ^ (mask & (1 << bit) != 0);
        }
        rows.solve(devices, Sample::step(at, at), roff)?;
        if passive
            .iter()
            .all(|&i| margin(&devices[i], &rows.x).unwrap() >= 0.)
        {
            return Ok(());
        }
    }
    let margins = passive
        .iter()
        .map(|&i| {
            let d = &devices[i];
            format!(
                "{} row {} margin {:.17e}",
                d.id,
                d.branch(),
                margin(d, &rows.x).unwrap()
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    Err(failure(
        at,
        devices,
        format!("No admissible PWM right limit: {margins}"),
    ))
}

/// Localize each bracketed loss of a mode and take the earliest crossing.
/// Trial solves keep the original left storage and its slopes.
fn crossing(
    rows: &mut Rows,
    devices: &[Device],
    start: f64,
    end: f64,
    roff: f64,
) -> Result<Option<(f64, usize)>, Error> {
    let candidates = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| margin(d, &rows.x).filter(|m| *m < 0.).map(|_| i))
        .collect::<Vec<_>>();
    let mut first = None;
    for i in candidates {
        let (mut lo, mut hi) = (start, end);
        while hi - lo > ROOT_TIME_TOLERANCE {
            let mid = lo.midpoint(hi);
            rows.solve(devices, Sample::step(mid, start), roff)?;
            if margin(&devices[i], &rows.x).unwrap() >= 0. {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        if first.is_none_or(|(at, _)| hi < at) {
            first = Some((hi, i));
        }
    }
    Ok(first)
}

pub fn simulate(
    document: &Document,
    roff: f64,
    audit_enabled: bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep, Option<RsmAudit>), Error> {
    let circuit = document.circuit();
    let settings = &circuit.simulation;
    let mut kinds = circuit
        .parts
        .values()
        .map(|p| p.kind.as_str())
        .collect::<Vec<_>>();
    kinds.sort_unstable();
    if kinds
        != [
            "capacitor",
            "dc",
            "diode",
            "ground",
            "inductor",
            "nmos",
            "pwm",
            "resistor",
            "voltmeter",
        ]
        || settings.output_step_s.is_some()
    {
        return Err(Error::invalid(
            "simulation",
            "Expected the #427 boost circuit with full output",
        ));
    }
    if !matches!(roff, 1e6 | 1e7 | 1e8) {
        return Err(Error::invalid("Roff", "Expected 1, 10 or 100 MΩ"));
    }
    let connections = circuit.connections();
    let signal_probes = signal_probes(document, &connections);
    let mut control = Control::compile(document, &connections, &signal_probes)?;
    let (mut devices, size, clocks) =
        assemble(document, &connections, &signal_probes, control.as_ref())?;
    let control = control.as_mut().expect("fixed PWM block");
    let (integration, _) = IntegrationStep::from_control(settings.time_step_s, Some(control));
    let clock = &clocks[0];
    let probes = devices
        .iter()
        .enumerate()
        .flat_map(|(i, d)| {
            [RecordQuantity::Voltage, RecordQuantity::Current]
                .into_iter()
                .filter(move |&q| d.record.enabled(q))
                .map(move |q| (i, q))
        })
        .collect::<Vec<_>>();
    let channels = probes.iter().map(|&(i, q)| {
        let unit = q.unit();
        Channel {
            name: format!("{}_{unit}", devices[i].id),
            unit: unit.into(),
        }
    });
    let mut wave = Waveform::new(channels.chain(control.channels()));
    let mut rows = Rows::new(size);
    let mut audit = audit_enabled.then(RsmAudit::default);
    let mut time = 0.;
    let mut tick = 1;
    loop {
        let edge = clock.next_edge(time);
        let interior = time.midpoint(edge);
        let previous = audit
            .as_ref()
            .map(|_| devices.iter().map(|d| d.conducting).collect::<Vec<_>>());
        update_drives(
            &mut devices,
            &clocks,
            Sample {
                interior,
                ..Sample::step(time, time)
            },
        );
        control.set_pwm_output(clock.output, clock.is_high(interior));
        resolve_pwm(&mut rows, &mut devices, time, roff)?;
        if let (Some(audit), Some(previous)) = (&mut audit, previous)
            && time > 0.
        {
            for (d, was_on) in devices.iter().zip(previous) {
                if d.conducting != was_on {
                    audit.events.push(Event {
                        time_s: time,
                        part: d.id.into(),
                        on: d.conducting,
                        pwm: true,
                        row: d.branch(),
                        left_voltage_v: None,
                        left_current_a: None,
                        right_voltage_v: d.voltage(&rows.x),
                        right_current_a: rows.x[d.branch()],
                    });
                }
            }
        }
        rows.audit(&mut audit, &devices, time);
        update_history(&mut devices, &rows.x, 0.);
        push_row(&mut wave, &devices, &probes, Some(control), time, &rows.x)?;
        while time < edge && time < settings.stop_time_s {
            let grid = tick as f64 * integration.applied_s;
            let end = if same_clock_time(grid, edge) {
                edge
            } else {
                grid.min(edge)
            }
            .min(settings.stop_time_s);
            if end <= time {
                return Err(failure(time, &devices, "Non-advancing grid"));
            }
            let sample = Sample::step(end, time);
            rows.solve(&devices, sample, roff)?;
            let natural = crossing(&mut rows, &devices, time, end, roff)?;
            let at = if let Some((at, _)) = natural {
                rows.solve(&devices, Sample::step(at, time), roff)?;
                at
            } else {
                end
            };
            rows.audit(&mut audit, &devices, at);
            update_history(&mut devices, &rows.x, at - time);
            push_row(&mut wave, &devices, &probes, Some(control), at, &rows.x)?;
            time = at;
            if same_clock_time(time, grid) {
                tick += 1;
            }
            if let Some((_, i)) = natural {
                let d = &devices[i];
                let left = audit
                    .as_ref()
                    .map(|_| (d.voltage(&rows.x), rows.x[d.branch()]));
                devices[i].conducting ^= true;
                rows.solve(&devices, Sample::step(at, at), roff)?;
                if let Some(d) = devices
                    .iter()
                    .find(|d| margin(d, &rows.x).is_some_and(|m| m < 0.))
                {
                    return Err(failure(
                        at,
                        &devices,
                        format!(
                            "Bracketed right limit violates {} row {} margin {:.17e}",
                            d.id,
                            d.branch(),
                            margin(d, &rows.x).unwrap()
                        ),
                    ));
                }
                rows.audit(&mut audit, &devices, at);
                update_history(&mut devices, &rows.x, 0.);
                push_row(&mut wave, &devices, &probes, Some(control), at, &rows.x)?;
                if let Some(audit) = &mut audit {
                    let d = &devices[i];
                    audit.events.push(Event {
                        time_s: at,
                        part: d.id.into(),
                        on: d.conducting,
                        pwm: false,
                        row: d.branch(),
                        left_voltage_v: left.map(|(v, _)| v),
                        left_current_a: left.map(|(_, i)| i),
                        right_voltage_v: d.voltage(&rows.x),
                        right_current_a: rows.x[d.branch()],
                    });
                }
            }
        }
        if time == settings.stop_time_s {
            break;
        }
    }
    Ok((wave, vec![], integration, audit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc_matches_trapezoidal_closed_form() {
        let device = |id, kind, branch| Device {
            id,
            kind,
            p: Some(0),
            n: None,
            branch,
            record: Record::default(),
            series_resistance: 0.,
            driven: false,
            conducting: false,
            winding_history: None,
        };
        let mut devices = [
            device(
                "R",
                Kind::Resistance {
                    ohms: 2.,
                    input: None,
                },
                None,
            ),
            device(
                "C",
                Kind::Storage(Storage::new(Variable::Voltage, 0.5, 3.)),
                Some(1),
            ),
        ];
        let mut rows = Rows::new(2);
        for tick in 0..=3 {
            let time = f64::from(tick) * 0.25;
            let sample = Sample::step(time, (time - 0.25).max(0.));
            rows.solve(&devices, sample, 1e7).unwrap();
            assert!((rows.x[0] - 3. * (7_f64 / 9.).powi(tick)).abs() < 1e-14);
            update_history(&mut devices, &rows.x, sample.h);
        }
    }
}
