//! #427 finite-resistance switching experiment. All trial and accepted rows use binary64.
use super::*;

const RON: f64 = 1e-5;
const MARGIN_FLOOR: f64 = -1e-10;

struct Rows {
    a: Vec<Vec<f64>>,
    b: Vec<f64>,
    lu: Vec<Vec<f64>>,
    x: Vec<f64>,
    gauges: Vec<usize>,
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
            gauges: Vec::new(),
        }
    }

    fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        roff: f64,
        method: IntegrationMethod,
    ) -> Result<(), Error> {
        use constitutive::Matrix;
        self.b.fill(0.);
        for row in &mut self.a {
            row.fill(0.);
        }
        for d in devices {
            if matches!(d.kind, Kind::Nmos(_) | Kind::Diode | Kind::TimedSwitch(_)) {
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
            } else if method == IntegrationMethod::BackwardEuler
                && let Some(mut storage) = d.storage()
            {
                storage.slope = None;
                let mut branch = d.clone();
                branch.kind = Kind::Storage(storage);
                constitutive::assemble(self, &branch, sample);
            } else {
                constitutive::assemble(self, d, sample);
            }
        }
        self.lu.clone_from(&self.a);
        for &i in &self.gauges {
            self.lu[i].fill(0.);
            self.lu[i][i] = 1.;
        }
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

// One free common-mode voltage per galvanically isolated island. The
// transformer relates differential voltages, so each port is joined separately.
fn floating_references(devices: &[Device], size: usize) -> Vec<usize> {
    let nodes = devices
        .iter()
        .filter_map(|d| d.branch)
        .min()
        .unwrap_or(size);
    let mut parent = (0..=nodes).collect::<Vec<_>>();
    let mut join = |p: Node, n: Node| {
        let i = component_root(&mut parent, p.unwrap_or(nodes));
        let j = component_root(&mut parent, n.unwrap_or(nodes));
        parent[i.max(j)] = i.min(j);
    };
    for d in devices
        .iter()
        .filter(|d| !matches!(d.kind, Kind::Voltmeter))
    {
        join(d.p, d.n);
        if let Some((p, n, _)) = d.transformer() {
            join(p, n);
        }
    }
    let grounded = component_root(&mut parent, nodes);
    (0..nodes)
        .filter(|&i| i != grounded && component_root(&mut parent, i) == i)
        .collect()
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RsmAudit {
    evaluated_rows: usize,
    maximum: RowMaximum,
    forced_modes: usize,
    storage_overwrites: usize,
    events: Vec<Event>,
    damping: DampingAudit,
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

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct DampingAudit {
    pwm_starts: usize,
    natural_starts: usize,
    interrupted: usize,
    half_steps: usize,
    full_width_planned: usize,
    short_width_planned: usize,
    matches_full_tr_coefficients: usize,
    midpoints: Vec<DampingMidpoint>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DampingMidpoint {
    time_s: f64,
    switch_voltage_v: f64,
    both_off: bool,
}

/// Two BE stages after an accepted switch transition.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Damping {
    #[default]
    Inactive,
    Start,
    Finish,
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

fn update_history(devices: &mut [Device], x: &[f64], h: f64, method: IntegrationMethod) {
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
                Variable::Voltage if method == IntegrationMethod::BackwardEuler => {
                    storage.state + h * slope
                }
                Variable::Voltage => storage.state + (h * 0.5) * (storage.slope.unwrap() + slope),
            };
        }
        storage.slope = Some(slope);
        d.kind = Kind::Storage(storage);
    }
}

fn invalid_margin(d: &Device, x: &[f64]) -> bool {
    margin(d, x).is_some_and(|m| m < MARGIN_FLOOR)
}

fn instant(
    rows: &mut Rows,
    devices: &[Device],
    at: f64,
    roff: f64,
    step: f64,
) -> Result<(), Error> {
    let be = IntegrationMethod::BackwardEuler;
    rows.solve(devices, Sample::step(at, at), roff, be)
        .or_else(|_| {
            // A held-current cutset or a redundant held-voltage loop can leave
            // the instantaneous matrix singular. Read the limit with a positive
            // companion width, without committing any storage increment.
            rows.solve(
                devices,
                Sample {
                    h: step * 1e-4,
                    ..Sample::step(at, at)
                },
                roff,
                be,
            )
        })
}

fn resolve_modes(
    rows: &mut Rows,
    devices: &mut [Device],
    at: f64,
    roff: f64,
    step: f64,
) -> Result<(), Error> {
    instant(rows, devices, at, roff, step)?;
    if !devices.iter().any(|d| invalid_margin(d, &rows.x)) {
        return Ok(());
    }
    let passive: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| switch_sign(d).map(|_| i))
        .collect();
    let seed: Vec<_> = passive.iter().map(|&i| devices[i].conducting).collect();
    // Update the violated junctions together first (e.g. opposite bridge
    // arms). If that cycles, try the nearby modes in the small bridge set.
    for _ in 0..4 {
        for &i in &passive {
            devices[i].conducting ^= invalid_margin(&devices[i], &rows.x);
        }
        instant(rows, devices, at, roff, step)?;
        if passive
            .iter()
            .all(|&i| !invalid_margin(&devices[i], &rows.x))
        {
            return Ok(());
        }
    }
    for mask in 1..1 << passive.len().min(12) {
        for (bit, (&i, &on)) in passive.iter().zip(&seed).enumerate() {
            devices[i].conducting = on ^ (mask & (1 << bit.min(12)) != 0);
        }
        instant(rows, devices, at, roff, step)?;
        if passive
            .iter()
            .all(|&i| !invalid_margin(&devices[i], &rows.x))
        {
            return Ok(());
        }
    }
    Err(failure(at, devices, "No finite-resistance switch mode"))
}

/// Localize each bracketed loss of a mode and take the earliest crossing.
/// Trial solves keep the original left storage and its slopes.
fn crossing(
    rows: &mut Rows,
    devices: &[Device],
    start: f64,
    end: f64,
    roff: f64,
    method: IntegrationMethod,
) -> Result<Option<(f64, usize)>, Error> {
    let candidates = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            margin(d, &rows.x)
                .filter(|&m| m < MARGIN_FLOOR)
                .map(|m| (i, m))
        })
        .collect::<Vec<_>>();
    let mut first = None;
    for (i, mut after) in candidates {
        let mut before = None;
        let (mut lo, mut hi) = (start, end);
        let width = ROOT_TIME_TOLERANCE.min((end - start) / 16.);
        while hi - lo > width && !same_clock_time(lo, hi) {
            let mid = lo.midpoint(hi);
            if mid <= lo || mid >= hi {
                break;
            }
            rows.solve(devices, Sample::step(mid, start), roff, method)?;
            let value = margin(&devices[i], &rows.x).expect("passive junction");
            if value >= MARGIN_FLOOR {
                lo = mid;
                before = Some(value);
            } else {
                hi = mid;
                after = value;
            }
        }
        // Interpolate inside the final bracket to avoid turning a small
        // voltage overshoot into a large Ron current at capacitor clamping.
        if let Some(before) = before {
            let fraction = (before - MARGIN_FLOOR) / (before - after);
            let at = lo + (hi - lo) * (fraction + 0.01 * (1. - fraction));
            if at > lo && at < hi {
                rows.solve(devices, Sample::step(at, start), roff, method)?;
                if invalid_margin(&devices[i], &rows.x) {
                    hi = at;
                }
            }
        }
        if first.is_none_or(|(at, _)| hi < at) {
            first = Some((hi, i));
        }
    }
    Ok(first)
}

// A trial electrically advances from the current accepted storage while the
// cloned controller measures its interval from the last control boundary.
fn comparator_edges<'a>(
    control: &Control<'a>,
    trial: &mut Control<'a>,
    start_control: f64,
    devices: &[Device<'a>],
    rows: &mut Rows,
    start: f64,
    end: f64,
    roff: f64,
    method: IntegrationMethod,
    crossings: &mut Vec<ComparatorEdge>,
    differences: &mut [f64],
) -> Result<f64, Error> {
    let mut evaluate = |at, solve, differences: &mut [f64]| {
        if solve && control.has_electrical_sensors() {
            rows.solve(devices, Sample::step(at, start), roff, method)?;
        }
        trial.reset_trial(control);
        trial.trial_differences(
            at,
            at - start_control,
            read_for_devices(devices, &rows.x),
            differences,
        )
    };
    evaluate(end, false, differences)?;
    let mut first = end;
    // Root probes write scratch differences. Read the candidate set from
    // the common endpoint before starting any root probe.
    let candidates = control
        .comparator_outputs()
        .iter()
        .zip(differences.iter().copied())
        .enumerate()
        .filter_map(|(index, (&output, difference))| {
            let high = control.gate_high("comparator", output, start);
            match high {
                Ok(high) if difference == 0. || (difference > 0.) == high => None,
                Ok(high) => Some(Ok((index, output, high, difference))),
                Err(e) => Some(Err(e)),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    for (index, output, high, mut after) in candidates {
        let (mut lo, mut hi) = (start, end);
        while hi - lo > ROOT_TIME_TOLERANCE && !same_clock_time(lo, hi) {
            let mid = lo.midpoint(hi);
            evaluate(mid, true, differences)?;
            let value = differences[index];
            if (value > 0.) == high || value == 0. {
                lo = mid;
            } else {
                hi = mid;
                after = value;
            }
        }
        save_comparator_edge(
            &mut first,
            crossings,
            hi,
            ComparatorEdge {
                output,
                high: !high,
                difference: after,
            },
        );
    }
    Ok(first)
}

pub fn simulate(
    document: &Document,
    roff: f64,
    damp: bool,
    audit_enabled: bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep, Option<RsmAudit>), Error> {
    if !matches!(roff, 1e6 | 1e7 | 1e8) {
        return Err(Error::invalid("Roff", "Expected 1, 10 or 100 MΩ"));
    }
    let settings = &document.circuit().simulation;
    let base_method = settings.integration_method;
    let damp = damp && base_method == IntegrationMethod::Trapezoidal;
    let connections = document.circuit().connections();
    let signal_probes = signal_probes(document, &connections);
    let mut control = Control::compile(document, &connections, &signal_probes)?;
    let (mut devices, size, mut clocks) =
        assemble(document, &connections, &signal_probes, control.as_ref())?;
    let (integration, divisions) =
        IntegrationStep::from_control(settings.time_step_s, control.as_ref());
    let step = integration.applied_s;
    let stop = settings.stop_time_s;
    let grid_time = |tick: u64| {
        if tick % divisions == 0 {
            (tick / divisions) as f64 * settings.time_step_s
        } else {
            tick as f64 * step
        }
    };
    let stride = settings
        .output_step_s
        .map(|output| ((output / settings.time_step_s).round() as u64).saturating_mul(divisions));
    let record = |tick, at| {
        at == stop
            || stride
                .is_none_or(|stride| same_clock_time(at, grid_time(tick)) && tick % stride == 0)
    };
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
    let switches = devices
        .iter()
        .filter_map(|d| match d.kind {
            Kind::TimedSwitch(switch) => Some(switch),
            _ => None,
        })
        .collect::<Vec<_>>();
    let resistors = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| match d.kind {
            Kind::Resistance {
                input: Some(input), ..
            } => Some((i, input)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let sampled = clocks
        .iter()
        .enumerate()
        .filter(|(_, c)| c.sampled.is_some())
        .map(|(i, c)| (c.id, i, c.output))
        .collect::<Vec<_>>();
    let digital = clocks
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.digital.is_some().then_some(i))
        .collect::<Vec<_>>();
    // Include recorded clocks as boundaries, also when they only drive a scope.
    let use_clock = vec![true; clocks.len()];
    let can_merge = resistors.is_empty()
        && sampled.is_empty()
        && digital.is_empty()
        && control
            .as_ref()
            .is_none_or(|c| !c.active() && !c.has_observation_events());
    let channels = probes.iter().map(|&(i, q)| {
        let unit = q.unit();
        Channel {
            name: format!("{}_{unit}", devices[i].id),
            unit: unit.into(),
        }
    });
    let mut wave = Waveform::new(channels.chain(control.iter().flat_map(Control::channels)));
    let mut rows = Rows::new(size);
    rows.gauges = floating_references(&devices, size);
    let mut probe_rows = Rows::new(size);
    probe_rows.gauges.clone_from(&rows.gauges);
    let mut audit = audit_enabled.then(RsmAudit::default);
    let mut previous_modes = Vec::new();
    let mut previous_electrical = Vec::new();
    let mut pending = Vec::new();
    if let Some(c) = &mut control {
        for clock in clocks.iter().filter(|c| c.digital.is_none()) {
            c.set_pwm_output(clock.output, clock.is_high(0.));
        }
        c.prepare_initial(step.min(stop), &clocks)?;
        update_comparator_gates(&mut devices, c, 0.)?;
        for &(id, index, output) in &sampled {
            if c.initially_known(output) {
                let duty = c.duty(output);
                clocks[index].latch_initial(duty);
                c.latch_pwm(id, 0, clocks[index].pulse.frequency, duty);
                c.set_pwm_output(output, clocks[index].is_high(0.));
            } else {
                pending.push((id, index, output));
            }
        }
        update_resistances(&mut devices, &resistors, c, 0., true)?;
        hold_unknown_inverted_gates(&mut devices, c, &pending);
    }
    update_drives(&mut devices, &clocks, Sample::step(0., 0.));
    resolve_modes(&mut rows, &mut devices, 0., roff, step)?;
    update_history(&mut devices, &rows.x, 0., base_method);
    let mut time = 0.;
    let mut control_time = 0.;
    let mut tick = 1;
    let mut crossings = Vec::new();
    let mut trial = control
        .as_ref()
        .filter(|c| !c.comparator_outputs().is_empty())
        .cloned();
    let mut differences = vec![0.; trial.as_ref().map_or(0, |c| c.comparator_outputs().len())];
    let mut boundary = true;
    let mut natural: Option<usize> = None;
    let mut damping = Damping::Inactive;
    let mut damping_end = 0.;
    loop {
        let grid = grid_time(tick);
        let on_grid = same_clock_time(grid, time);
        let left_recorded = time != 0. && (boundary || natural.is_some()) && record(tick, time);
        if left_recorded {
            push_row(
                &mut wave,
                &devices,
                &probes,
                control.as_ref(),
                time,
                &rows.x,
            )?;
        }
        if audit.is_some() {
            previous_modes.clear();
            previous_modes.extend(devices.iter().map(|d| d.conducting));
            previous_electrical.clone_from(&rows.x);
        }
        let mut switching = false;
        let mut control_changed = false;
        if boundary && let Some(c) = &mut control {
            let read = read_for_devices(&devices, &rows.x);
            let probe_end = grid_time(tick + u64::from(on_grid));
            let mut probe = |c: &Control<'_>, output, start| {
                c.right_comparator_level(output, start, probe_end, &clocks, |at| {
                    probe_rows.solve(&devices, Sample::step(at, start), roff, base_method)?;
                    c.probe_comparator(
                        output,
                        start,
                        at,
                        time == 0.,
                        &mut read_for_devices(&devices, &probe_rows.x),
                    )
                })
            };
            if time == 0. {
                for &(id, _, _) in &pending {
                    c.preserve_pwm_inputs(id);
                }
                c.capture(0., false, &read)?;
                c.finish_initial(&clocks, &mut probe, read)?;
                for &(id, index, output) in &pending {
                    let duty = c.duty(output);
                    clocks[index].latch_initial(duty);
                    c.latch_pwm(id, 0, clocks[index].pulse.frequency, duty);
                    c.set_pwm_output(output, clocks[index].is_high(0.));
                }
                switching |= release_held_gates(&mut devices);
            } else {
                for &(id, index, _) in &sampled {
                    if clocks[index].cycle_starts_at(time) {
                        c.preserve_pwm_inputs(id);
                    }
                }
                control_changed |= c.capture(time, time == stop, &read)?;
                control_changed |= c.run_step(
                    &clocks,
                    time,
                    time - control_time,
                    time == stop,
                    &crossings,
                    Some(&mut probe),
                    read,
                )?;
            }
            let mut latched = time == 0.;
            if time > 0. {
                for &(id, index, output) in &sampled {
                    let clock = &mut clocks[index];
                    let duty = c.duty(output);
                    if let Some(cycle) = clock.advance(time, duty).1 {
                        c.latch_pwm(id, cycle, clock.pulse.frequency, duty);
                        latched = true;
                    }
                }
            }
            for &index in &digital {
                control_changed |= advance_digital(&mut clocks[index], c, time, time == stop)?.1;
            }
            if latched {
                control_changed |=
                    c.capture_after_latch(time, time == stop, read_for_devices(&devices, &rows.x))?;
            }
            update_comparator_gates(&mut devices, c, time)?;
            switching |= update_resistances(&mut devices, &resistors, c, time, false)?;
            control_time = time;
        }
        if let Some(i) = natural {
            devices[i].conducting ^= true;
        }
        if boundary || natural.is_some() {
            let drives = devices.iter().map(|d| d.driven).collect::<Vec<_>>();
            let reserved =
                next_discontinuity(time, &clocks, &use_clock, &switches, control.as_ref());
            let right = time.midpoint(reserved.min(grid_time(tick + u64::from(on_grid))));
            update_drives(
                &mut devices,
                &clocks,
                Sample {
                    interior: right,
                    ..Sample::step(time, time)
                },
            );
            switching |= devices.iter().zip(drives).any(|(d, was)| d.driven != was);
        }
        if switching || natural.is_some() || time == 0. {
            resolve_modes(&mut rows, &mut devices, time, roff, step)?;
            rows.audit(&mut audit, &devices, time);
            update_history(&mut devices, &rows.x, 0., base_method);
            if let Some(audit) = &mut audit
                && time > 0.
            {
                for (d, &was) in devices.iter().zip(&previous_modes) {
                    if d.conducting != was {
                        audit.events.push(Event {
                            time_s: time,
                            part: d.id.into(),
                            on: d.conducting,
                            pwm: switching,
                            row: d.branch(),
                            left_voltage_v: (!switching).then(|| d.voltage(&previous_electrical)),
                            left_current_a: (!switching).then(|| previous_electrical[d.branch()]),
                            right_voltage_v: d.voltage(&rows.x),
                            right_current_a: rows.x[d.branch()],
                        });
                    }
                }
            }
            if damp
                && (time > 0.
                    || devices
                        .iter()
                        .any(|d| matches!(d.kind, Kind::Nmos(_)) && d.driven))
            {
                if let Some(a) = &mut audit {
                    a.damping.interrupted += usize::from(damping != Damping::Inactive);
                    if switching || time == 0. {
                        a.damping.pwm_starts += 1;
                    } else {
                        a.damping.natural_starts += 1;
                    }
                }
                damping = Damping::Start;
            }
        }
        if time == 0. || left_recorded && (switching || natural.is_some() || control_changed) {
            push_row(
                &mut wave,
                &devices,
                &probes,
                control.as_ref(),
                time,
                &rows.x,
            )?;
        }
        if time == stop {
            break;
        }
        if on_grid {
            tick += 1;
        }
        let grid = grid_time(tick);
        let reserved = next_discontinuity(time, &clocks, &use_clock, &switches, control.as_ref())
            .min(
                control
                    .as_ref()
                    .map_or(f64::INFINITY, |c| c.next_event(time, false)),
            );
        let boundary_end = grid.min(stop);
        let mut end = if same_clock_time(boundary_end, reserved) {
            boundary_end
        } else {
            boundary_end.min(reserved)
        };
        if same_clock_time(end, stop) {
            end = stop;
        }
        if damping == Damping::Start {
            // The tiny remainder before a grid tick cannot damp the stiff
            // blocking mode. Take two ordinary BE half steps across that
            // tick when it has no scheduled command or control evaluation.
            let following = grid_time(tick + 1);
            if can_merge
                && natural.is_some()
                && end == grid
                && grid - time < step * 0.5
                && following <= reserved
                && following <= stop
            {
                end = following;
            }
            damping_end = end;
            if let Some(a) = &mut audit {
                if end - time >= step * 0.5 {
                    a.damping.full_width_planned += 1;
                } else {
                    a.damping.short_width_planned += 1;
                }
            }
        } else if damping == Damping::Finish {
            end = damping_end;
        }
        let (target, method) = match damping {
            Damping::Start => (time.midpoint(end), IntegrationMethod::BackwardEuler),
            Damping::Finish => (end, IntegrationMethod::BackwardEuler),
            Damping::Inactive => (end, base_method),
        };
        if target <= time {
            return Err(failure(
                time,
                &devices,
                "Non-advancing grid or control clock",
            ));
        }
        rows.solve(&devices, Sample::step(target, time), roff, method)?;
        let crossing = crossing(&mut rows, &devices, time, target, roff, method)?;
        let mut at = crossing.map_or(target, |(at, _)| at);
        if crossing.is_some() {
            rows.solve(&devices, Sample::step(at, time), roff, method)?;
        }
        let prior_endpoint = at;
        crossings.clear();
        if let (Some(c), Some(trial)) = (&control, &mut trial) {
            at = comparator_edges(
                c,
                trial,
                control_time,
                &devices,
                &mut rows,
                time,
                at,
                roff,
                method,
                &mut crossings,
                &mut differences,
            )?;
        }
        natural = crossing.filter(|(root, _)| *root == at).map(|(_, i)| i);
        let midpoint =
            damping == Damping::Start && natural.is_none() && crossings.is_empty() && at == target;
        if at != prior_endpoint
            || !crossings.is_empty()
                && control
                    .as_ref()
                    .is_some_and(Control::has_electrical_sensors)
        {
            rows.solve(&devices, Sample::step(at, time), roff, method)?;
        }
        if let Some(a) = &mut audit
            && damping != Damping::Inactive
        {
            a.damping.half_steps += 1;
            a.damping.interrupted += usize::from(natural.is_some() || !crossings.is_empty());
            if same_clock_time(at - time, step * 0.5) {
                a.damping.matches_full_tr_coefficients += 1;
            }
            if midpoint && let Some(d) = devices.iter().find(|d| matches!(d.kind, Kind::Nmos(_))) {
                a.damping.midpoints.push(DampingMidpoint {
                    time_s: at,
                    switch_voltage_v: d.voltage(&rows.x),
                    both_off: devices
                        .iter()
                        .filter(|d| matches!(d.kind, Kind::Nmos(_) | Kind::Diode))
                        .all(|d| !d.driven && !d.conducting),
                });
            }
        }
        rows.audit(&mut audit, &devices, at);
        update_history(&mut devices, &rows.x, at - time, method);
        if !midpoint && at > grid && !same_clock_time(at, grid) {
            // Use the damped endpoint as the output value on the one crossed
            // grid tick. It is a scope sample only, never control/storage input.
            if record(tick, grid) {
                push_row(
                    &mut wave,
                    &devices,
                    &probes,
                    control.as_ref(),
                    grid,
                    &rows.x,
                )?;
            }
            tick += 1;
        }
        time = at;
        boundary = !crossings.is_empty() || !midpoint && (at == end || same_clock_time(at, grid));
        damping = if midpoint {
            Damping::Finish
        } else {
            Damping::Inactive
        };
    }
    Ok((wave, source_paths(&devices, step), integration, audit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc_matches_trapezoidal_and_damped_closed_forms() {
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
        let initial = [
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
        for damp in [false, true] {
            let mut devices = initial.clone();
            let mut rows = Rows::new(2);
            let tr = IntegrationMethod::Trapezoidal;
            let be = IntegrationMethod::BackwardEuler;
            let mut time = 0.;
            let mut expected = 3.;
            let mut steps = vec![(0., tr)];
            if damp {
                steps.extend([(0.125, be), (0.25, be)]);
            } else {
                steps.push((0.25, tr));
            }
            steps.extend([(0.5, tr), (0.75, tr)]);
            for (target, method) in steps {
                let sample = Sample::step(target, time);
                rows.solve(&devices, sample, 1e7, method).unwrap();
                expected *= match method {
                    IntegrationMethod::BackwardEuler => 1. / (1. + sample.h),
                    IntegrationMethod::Trapezoidal => (1. - sample.h / 2.) / (1. + sample.h / 2.),
                };
                assert!((rows.x[0] - expected).abs() < 1e-14);
                update_history(&mut devices, &rows.x, sample.h, method);
                time = target;
            }
        }
    }
}
