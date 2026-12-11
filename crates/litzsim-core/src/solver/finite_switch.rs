//! Finite-resistance transient switching with binary64 MNA.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
const MARGIN_FLOOR: f64 = -1e-10;
const ROOT_STEP_FRACTION: f64 = 1e-3;
const FACTOR_CACHE_SIZE: usize = 32;
const INSTANT_PROBE_FRACTION: f64 = 1e-4;
const STORAGE_PROBE_RATIO: f64 = 1. / 16.;

fn normalized_sample(mut sample: Sample, step: f64) -> Sample {
    let width = if sample.h <= step * 0.75 {
        step * 0.5
    } else {
        step
    };
    if sample.is_fixed_h(width) {
        sample.h = width;
    }
    sample
}

struct Rows {
    a: Vec<Vec<f64>>,
    b: Vec<f64>,
    x: Vec<f64>,
    gauges: Vec<usize>,
    step: f64,
    key: Vec<u64>,
    factors: BTreeMap<Vec<u64>, factor::Factors>,
    stamp_matrix: bool,
    source_values: Vec<f64>,
    sources: Vec<usize>,
}

impl constitutive::Matrix for Rows {
    type Value = f64;

    fn add(&mut self, row: Node, col: Node, value: f64) {
        if self.stamp_matrix
            && let (Some(i), Some(j)) = (row, col)
        {
            self.a[i][j] += value;
        }
    }

    fn rhs(&mut self, row: usize, value: f64) {
        self.b[row] = value;
    }
}

impl Rows {
    fn new(size: usize, step: f64, devices: &[Device]) -> Self {
        let sources = devices
            .iter()
            .enumerate()
            .filter_map(|(i, d)| matches!(d.kind, Kind::SignalSource { .. }).then_some(i))
            .collect();
        Self {
            a: vec![vec![0.; size]; size],
            b: vec![0.; size],
            x: vec![0.; size],
            gauges: Vec::new(),
            step,
            key: Vec::new(),
            factors: BTreeMap::new(),
            stamp_matrix: true,
            source_values: Vec::new(),
            sources,
        }
    }

    /// Whether a source command stepped since the previous control boundary
    /// at `from`. A held continuous command keeps the integration method;
    /// see `Control::jumps`.
    fn source_steps(
        &self,
        devices: &[Device],
        control: &Control,
        from: f64,
        to: f64,
        left: &[f64],
    ) -> bool {
        self.sources.iter().any(|&i| {
            let d = &devices[i];
            let Kind::SignalSource { input, gain, .. } = d.kind else {
                unreachable!()
            };
            self.b[d.branch()] != gain * control.signal_value(input)
                && control.jumps(input, from, to, left)
        })
    }

    fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        method: IntegrationMethod,
        control: Option<&Control>,
    ) -> Result<(), Error> {
        self.solve_with_source_side(
            devices,
            sample,
            method,
            control,
            sample.time > sample.interval_start,
        )
    }

    fn solve_instant(
        &mut self,
        devices: &[Device],
        source_sample: Sample,
        width: f64,
        control: Option<&Control>,
    ) -> Result<(), Error> {
        // The companion width is independent of the source side. Preserve
        // the advancing endpoint inputs when testing a trial in an interval.
        self.solve_with_source_side(
            devices,
            Sample {
                h: width,
                ..Sample::step(source_sample.time, source_sample.time)
            },
            IntegrationMethod::BackwardEuler,
            control,
            source_sample.time > source_sample.interval_start,
        )
    }

    fn solve_with_source_side(
        &mut self,
        devices: &[Device],
        sample: Sample,
        method: IntegrationMethod,
        control: Option<&Control>,
        left_endpoint: bool,
    ) -> Result<(), Error> {
        use constitutive::Matrix;
        let sample = normalized_sample(sample, self.step);
        let cacheable = sample.h == 0. || sample.h == self.step || sample.h == self.step * 0.5;
        if cacheable {
            self.key.clear();
            let trap = method == IntegrationMethod::Trapezoidal;
            // The key tracks each storage row's effective width. TR at h
            // and BE at h/2 share A, but still stamp their own history RHS.
            for d in devices {
                if let Some(storage) = d.storage() {
                    let width = if trap && storage.slope.is_some() {
                        sample.h * 0.5
                    } else {
                        sample.h
                    };
                    self.key.push(width.to_bits());
                } else if let Some(bits) = d.mode_coefficient() {
                    self.key.push(bits);
                }
            }
        }
        self.stamp_matrix = !cacheable || !self.factors.contains_key(&self.key);
        self.b.fill(0.);
        if self.stamp_matrix {
            for row in &mut self.a {
                row.fill(0.);
            }
        }
        if left_endpoint && !self.sources.is_empty() {
            control
                .expect("compiled source inputs")
                .source_endpoint(sample.time, &mut self.source_values)?;
        }
        for d in devices {
            if let Kind::SignalSource {
                input,
                gain,
                voltage,
            } = d.kind
            {
                let signal = if left_endpoint {
                    self.source_values[input]
                } else {
                    control.expect("compiled source inputs").signal_value(input)
                };
                let command = gain * signal;
                if !command.is_finite() {
                    return Err(Error::invalid(
                        d.id,
                        format!("{}: non-finite source command at {} s", d.id, sample.time),
                    ));
                }
                let branch = d.branch();
                let k = Some(branch);
                self.add(d.p, k, 1.);
                self.add(d.n, k, -1.);
                if voltage {
                    self.add(k, d.p, 1.);
                    self.add(k, d.n, -1.);
                } else {
                    self.add(k, k, 1.);
                }
                self.rhs(branch, command);
            } else if matches!(d.kind, Kind::Nmos(_) | Kind::Diode | Kind::TimedSwitch(_)) {
                if !self.stamp_matrix {
                    continue;
                }
                let k = Some(d.branch());
                self.add(d.p, k, 1.);
                self.add(d.n, k, -1.);
                let (voltage, current) = if d.driven || d.conducting {
                    (1., -SWITCH_ON_OHMS)
                } else {
                    (-SWITCH_OFF_OHMS.recip(), 1.)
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
        self.x.copy_from_slice(&self.b);
        if self.stamp_matrix {
            for &i in &self.gauges {
                self.a[i].fill(0.);
                self.a[i][i] = 1.;
            }
            let factors = factor::Factors::build(&mut self.a)
                .map_err(|column| diagnose_constraint(devices, column, sample))?;
            factors.apply(&mut self.x);
            if cacheable {
                if self.factors.len() == FACTOR_CACHE_SIZE {
                    self.factors.clear();
                }
                self.factors.insert(self.key.clone(), factors);
            }
        } else {
            self.factors[&self.key].apply(&mut self.x);
        }
        if self.x.iter().any(|x| !x.is_finite()) {
            return Err(Error::new(
                "simulationFailed",
                format!("Non-finite solve at {} s", sample.time),
            ));
        }
        Ok(())
    }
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

fn margin_residual(d: &Device, x: &[f64]) -> Option<f64> {
    margin(d, x).map(|m| m - MARGIN_FLOOR)
}

fn invalid_margin(d: &Device, x: &[f64]) -> bool {
    margin_residual(d, x).is_some_and(|m| m < 0.)
}

fn instant(
    rows: &mut Rows,
    devices: &[Device],
    sample: Sample,
    step: f64,
    control: Option<&Control>,
) -> Result<bool, Error> {
    rows.solve_instant(devices, sample, 0., control)
        .map(|_| false)
        .or_else(|_| {
            // A held-current cutset or a redundant held-voltage loop can leave
            // the instantaneous matrix singular. Read the limit with a positive
            // companion width, without committing any storage increment.
            rows.solve_instant(devices, sample, step * INSTANT_PROBE_FRACTION, control)
                .map(|_| true)
        })
}

fn accept_source_conflicts(
    devices: &mut [Device],
    solutions: [&[f64]; 2],
    at: f64,
    step: f64,
    warning: &mut Option<Warning>,
) -> bool {
    let width = step * INSTANT_PROBE_FRACTION;
    let widths = [width, width * STORAGE_PROBE_RATIO];
    let mut changed = Vec::new();
    for d in devices {
        let Some(mut storage) = d.storage() else {
            continue;
        };
        let branch = d.branch();
        // The BE companion gives the change in stored voltage, including
        // when series resistance makes the terminal voltage different.
        let [change, short_change] = std::array::from_fn(|i| match storage.variable {
            Variable::Current => solutions[i][branch] - storage.state,
            Variable::Voltage => widths[i] * (solutions[i][branch] / storage.scale),
        });
        let tolerance = 64. * f64::EPSILON * storage.state.abs().max(1.);
        // Regular motion shrinks with the probe width. Treat a change as a
        // jump only when it persists at the shorter width with similar size.
        if short_change.abs() <= tolerance
            || (change - short_change).abs() > short_change.abs() / 4.
        {
            continue;
        }
        changed.push(d.id.to_owned());
        if storage.variable == Variable::Current {
            // Use the accepted right-limit current as history so the first
            // outgoing BE interval does not integrate the jump a second time.
            storage.state = solutions[0][branch];
            d.kind = Kind::Storage(storage);
        }
    }
    if changed.is_empty() {
        return false;
    }
    warning.get_or_insert_with(|| Warning {
        code: "sourceStorageConflict".into(),
        message: format!("Storage state changed discontinuously at {at} s. The voltage or current peak depends on the time step."),
        part_ids: changed,
        time_constant_s: 0.,
        time_step_s: step,
    });
    true
}

fn resolve_modes(
    rows: &mut Rows,
    devices: &mut [Device],
    sample: Sample,
    step: f64,
    control: Option<&Control>,
) -> Result<bool, Error> {
    let fallback = instant(rows, devices, sample, step, control)?;
    if !devices.iter().any(|d| invalid_margin(d, &rows.x)) {
        return Ok(fallback);
    }
    let passive: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| switch_sign(d).map(|_| i))
        .collect();
    let mut seen = BTreeSet::new();
    let mut single = false;
    // Update bridge arms together until a mode repeats. Then release or
    // close one junction at a time, comparing violations in amperes.
    for _ in 0..4 * passive.len() {
        let mode: Vec<_> = passive.iter().map(|&i| devices[i].conducting).collect();
        if !seen.insert(mode.clone()) && !single {
            single = true;
            seen.clear();
            seen.insert(mode.clone());
        }
        if single {
            let pivot = passive
                .iter()
                .enumerate()
                .filter_map(|(bit, &i)| {
                    let device = &devices[i];
                    let violation = margin(device, &rows.x)?;
                    if violation >= MARGIN_FLOOR {
                        return None;
                    }
                    let mut next = mode.clone();
                    next[bit] ^= true;
                    if seen.contains(&next) {
                        return None;
                    }
                    let current = if device.conducting {
                        violation
                    } else {
                        violation / SWITCH_OFF_OHMS
                    };
                    Some((i, current))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((i, _)) = pivot else {
                break;
            };
            devices[i].conducting ^= true;
        } else {
            for &i in &passive {
                devices[i].conducting ^= invalid_margin(&devices[i], &rows.x);
            }
        }
        let fallback = instant(rows, devices, sample, step, control)?;
        if passive
            .iter()
            .all(|&i| !invalid_margin(&devices[i], &rows.x))
        {
            return Ok(fallback);
        }
    }
    let mut error = Error::new(
        "simulationFailed",
        format!("Switch mode iteration limit at {} s", sample.time),
    );
    error.target_id = passive
        .iter()
        .map(|&i| &devices[i])
        .find(|device| invalid_margin(device, &rows.x))
        .map(|device| device.id.into());
    Err(error)
}

// Keep opposite signs around the crossing. A secant probe near one
// endpoint steps far enough to close the bracket if the estimate is good.
fn bracket_root(
    mut lo: f64,
    mut hi: f64,
    mut before: f64,
    mut after: f64,
    width: f64,
    mut evaluate: impl FnMut(f64) -> Result<f64, Error>,
) -> Result<(f64, f64), Error> {
    let mut iteration = 0;
    while hi - lo > width && !same_clock_time(lo, hi) {
        iteration += 1;
        let fraction = before / (before - after);
        let offset = width * 0.25;
        let mid = if iteration % 3 != 0 && before >= 0. && fraction.is_finite() {
            (lo + (hi - lo) * fraction).clamp(lo + offset, hi - offset)
        } else {
            lo.midpoint(hi)
        };
        if mid <= lo || mid >= hi {
            break;
        }
        let value = evaluate(mid)?;
        if value >= 0. {
            lo = mid;
            before = value;
        } else {
            hi = mid;
            after = value;
        }
    }
    // Refine the switched side with one checked interpolation. This also
    // limits the current spike from a voltage overshoot at a clamp.
    let fraction = before / (before - after);
    if before >= 0. && fraction.is_finite() {
        let at = lo + (hi - lo) * (fraction + 0.01 * (1. - fraction));
        if at > lo && at < hi {
            let value = evaluate(at)?;
            if value < 0. {
                return Ok((at, value));
            }
        }
    }
    Ok((hi, after))
}

/// Find the earliest loss of a mode that also fails the right-limit test.
/// Each junction gets one advancing bracket and at most one right-limit
/// bracket from the same accepted history, without accepting a rejected step.
fn crossing(
    rows: &mut Rows,
    devices: &[Device],
    left: &[f64],
    start: f64,
    end: f64,
    method: IntegrationMethod,
    control: Option<&Control>,
    mut right_margin: impl FnMut(&mut Rows, f64, usize) -> Result<f64, Error>,
) -> Result<Option<(f64, usize)>, Error> {
    let candidates = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            margin_residual(d, &rows.x)
                .filter(|&m| m < 0.)
                .map(|m| (i, m))
        })
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Ok(None);
    }
    let mut first = None;
    for (i, after) in candidates {
        let device = &devices[i];
        let width = (rows.step * ROOT_STEP_FRACTION).min((end - start) / 16.);
        let (mut at, _) = bracket_root(
            start,
            end,
            margin_residual(device, left).expect("passive junction"),
            after,
            width,
            |at| {
                rows.solve(devices, Sample::step(at, start), method, control)?;
                Ok(margin_residual(device, &rows.x).expect("passive junction"))
            },
        )?;
        // The advancing solve proposes a root. The instantaneous solve must
        // also reject the old mode at the storage reached by that root.
        let before = right_margin(rows, at, i)?;
        if before >= 0. {
            if at == end {
                continue;
            }
            let after = right_margin(rows, end, i)?;
            if after >= 0. {
                continue;
            }
            (at, _) = bracket_root(at, end, before, after, width, |trial| {
                right_margin(rows, trial, i)
            })?;
        }
        if first.is_none_or(|(earlier, _)| at < earlier) {
            first = Some((at, i));
        }
    }
    if first.is_none() {
        // The caller still needs the original advancing endpoint.
        rows.solve(devices, Sample::step(end, start), method, control)?;
    }
    Ok(first)
}

// A trial electrically advances from the accepted storage at `origin` while
// the cloned controller measures its interval from the last control boundary.
// `left` is the solution at `start`. Only comparators that drive the power
// stage (`power`) or only observers (`!power`) are searched.
fn comparator_edges<'a>(
    control: &Control<'a>,
    trial: &mut Control<'a>,
    start_control: f64,
    devices: &[Device<'a>],
    rows: &mut Rows,
    left: &[f64],
    origin: f64,
    start: f64,
    end: f64,
    method: IntegrationMethod,
    power: bool,
    crossings: &mut Vec<ComparatorEdge>,
    differences: &mut [f64],
) -> Result<f64, Error> {
    let mut differences_at = |at, x: &[f64], differences: &mut [f64]| {
        trial.reset_trial(control);
        trial.trial_differences(
            at,
            at - start_control,
            read_for_devices(devices, x),
            differences,
        )
    };
    differences_at(end, &rows.x, differences)?;
    let mut first = end;
    // Root probes write scratch differences. Read the candidate set from
    // the common endpoint before starting any root probe.
    let mut candidates = control
        .comparator_outputs()
        .iter()
        .zip(differences.iter().copied())
        .enumerate()
        .filter(|(_, (output, _))| control.drives_power(**output) == power)
        .filter_map(|(index, (&output, difference))| {
            let high = control.gate_high("comparator", output, start);
            match high {
                Ok(high) if difference == 0. || (difference > 0.) == high => None,
                Ok(high) => Some(Ok((index, output, high, difference, 0.))),
                Err(e) => Some(Err(e)),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !candidates.is_empty() {
        differences_at(start, left, differences)?;
        for (index, _, _, _, before) in &mut candidates {
            *before = differences[*index];
        }
    }
    let electrical = control.has_electrical_sensors();
    // A signal-only probe needs no MNA solve. Keep its narrow pulse and
    // sampler ordering resolution.
    let width = if electrical {
        rows.step * ROOT_STEP_FRACTION
    } else {
        ROOT_TIME_TOLERANCE
    }
    .min((end - start) / 16.);
    for (index, output, high, after, before) in candidates {
        let sign = if high { 1. } else { -1. };
        let (hi, after) = bracket_root(start, end, sign * before, sign * after, width, |at| {
            if electrical {
                rows.solve(devices, Sample::step(at, origin), method, Some(control))?;
            }
            differences_at(at, &rows.x, differences)?;
            Ok(sign * differences[index])
        })?;
        save_comparator_edge(
            &mut first,
            crossings,
            hi,
            ComparatorEdge {
                output,
                high: !high,
                difference: sign * after,
            },
        );
    }
    Ok(first)
}

/// Evaluate observation events in `(time, end]` from the accepted storage at
/// `time`. Each event solves the electrical trial and the cloned controller at
/// its own instant, then keeps only what that event changed. Observer
/// comparator crossings are found the same way. Events at a closing control
/// boundary are left to that boundary, with their comparator edges.
#[allow(clippy::too_many_arguments)]
fn observe_interval<'a>(
    control: &mut Control<'a>,
    mut search: Option<&mut Control<'a>>,
    differences: &mut [f64],
    devices: &[Device<'a>],
    clocks: &mut [Clock<'a>],
    physical: &[bool],
    rows: &mut Rows,
    probe_rows: &mut Rows,
    left: &[f64],
    accepted: &[f64],
    control_time: f64,
    time: f64,
    end: f64,
    closes: bool,
    method: IntegrationMethod,
    endpoint_edges: &mut Vec<ComparatorEdge>,
    probes: &[(usize, RecordQuantity)],
    record_from: Option<f64>,
    wave: &mut Waveform,
) -> Result<(), Error> {
    let monitor = control.has_monitor();
    let mut cursor = time;
    let mut cursor_x = left.to_vec();
    let mut edges = Vec::new();
    loop {
        let event = clocks
            .iter()
            .zip(physical)
            .filter(|(_, physical)| !**physical)
            .map(|(clock, _)| clock.next_edge(cursor))
            .fold(control.next_event(cursor, false), f64::min);
        let due = event < end || same_clock_time(event, end);
        if !due && !monitor {
            return Ok(());
        }
        let mut next = if due && !same_clock_time(event, end) {
            event
        } else {
            end
        };
        if next <= cursor {
            return Err(
                Error::new("simulationFailed", "Observation below clock resolution").with_hint(
                    "Check the sample frequencies and offsets on recorded control paths.",
                ),
            );
        }
        if next == end {
            rows.x.copy_from_slice(accepted);
        } else {
            rows.solve(devices, Sample::step(next, time), method, Some(control))?;
        }
        edges.clear();
        if monitor {
            let search = search.as_deref_mut().expect("observer comparator search");
            let found = comparator_edges(
                control,
                search,
                control_time,
                devices,
                rows,
                &cursor_x,
                time,
                cursor,
                next,
                method,
                false,
                &mut edges,
                differences,
            )?;
            if edges.is_empty() && !due {
                return Ok(());
            }
            if found != next || !edges.is_empty() && control.has_electrical_sensors() {
                next = found;
                rows.solve(devices, Sample::step(next, time), method, Some(control))?;
            }
        }
        let last = same_clock_time(next, end);
        if last && closes {
            endpoint_edges.append(&mut edges);
            return Ok(());
        }
        let record = record_from.is_some_and(|start| next >= start);
        let read = read_for_devices(devices, &rows.x);
        if record {
            push_row(wave, devices, probes, Some(control), next, &rows.x)?;
        }
        let mut trial = control.clone();
        trial.take_scratch(control);
        for (clock, &physical) in clocks.iter().zip(physical) {
            if !physical && clock.sampled.is_some() && clock.cycle_starts_at(next) {
                trial.preserve_pwm_inputs(clock.id, next, next - control_time, &read)?;
            }
        }
        trial.capture(next, next - control_time, false, &read)?;
        let mut probe = |c: &Control<'_>, output, at| {
            c.right_comparator_level(output, at, end, clocks, |t| {
                probe_rows.solve(devices, Sample::step(t, time), method, Some(c))?;
                c.probe_comparator(
                    output,
                    at,
                    t,
                    false,
                    &mut read_for_devices(devices, &probe_rows.x),
                )
            })
        };
        trial.observe(next, next - control_time, &edges, clocks, &mut probe, &read)?;
        let mut latched = false;
        for (clock, &physical) in clocks.iter_mut().zip(physical) {
            if physical || clock.sampled.is_none() {
                continue;
            }
            let duty = trial.duty(clock.output);
            let (_, cycle) = clock.advance(next, duty);
            if let Some(cycle) = cycle {
                trial.latch_pwm(clock.id, cycle, clock.pulse.frequency, duty);
                latched = true;
            }
        }
        if latched {
            trial.capture_after_latch(next, false, &read)?;
        }
        // Only the event's own observer outputs carry forward, and the row
        // shows those. Other controls stay at their accepted values, so a
        // continuous signal does not step back at the next boundary.
        control.take_scratch(&mut trial);
        let held = record.then(|| control.recorded_values(next).collect::<Vec<_>>());
        control.retain_observation_event(&trial, cursor, next);
        if let Some(held) = held
            && control.recorded_values(next).ne(held)
        {
            push_row(wave, devices, probes, Some(control), next, &rows.x)?;
        }
        if last {
            return Ok(());
        }
        cursor = next;
        cursor_x.copy_from_slice(&rows.x);
    }
}

pub(super) fn simulate(
    document: &Document,
    mut should_stop: impl FnMut(f64) -> bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep), Error> {
    let settings = &document.circuit().simulation;
    let base_method = settings.integration_method;
    let damp = base_method == IntegrationMethod::Trapezoidal;
    let connections = document.circuit().connections();
    let signal_probes = signal_probes(document, &connections);
    let mut control = Control::compile(document, &connections, &signal_probes)?;
    let super::assemble::Assembly {
        mut devices,
        size,
        mut clocks,
        gauges,
    } = assemble(document, &connections, &signal_probes, control.as_ref())?;
    let (integration, divisions) =
        IntegrationStep::from_control(settings.time_step_s, control.as_ref());
    let step = integration.applied_s;
    let stop = settings.stop_time_s;
    let output_start = document.output_start_s();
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
        at >= output_start
            && (at == stop
                || stride.is_none_or(|stride| {
                    same_clock_time(at, grid_time(tick)) && tick % stride == 0
                }))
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
    let mut phase_shift = document
        .control_parts()
        .filter(|(_, part)| part.kind == PHASE_SHIFT_PWM_KIND)
        .map(|(id, part)| {
            let output = control
                .as_ref()
                .expect("PWM is a control block")
                .output_index(id);
            (id, output, phase_shift_pwm::PhaseShiftPwm::new(part))
        })
        .collect::<Vec<_>>();
    let digital = clocks
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.digital.is_some().then_some(i))
        .collect::<Vec<_>>();
    // Clocks that only reach observers are observation events, evaluated
    // from the accepted state without splitting the step.
    let physical = clocks
        .iter()
        .map(|c| {
            control
                .as_ref()
                .is_none_or(|control| control.drives_power(c.output))
        })
        .collect::<Vec<_>>();
    let observing = control
        .as_ref()
        .is_some_and(Control::has_observation_events);
    let can_merge = resistors.is_empty()
        && sampled.is_empty()
        && digital.is_empty()
        && control
            .as_ref()
            .is_none_or(|c| !c.active() && !c.has_observation_events());
    let channels = probes.iter().map(|&(i, q)| {
        let unit = q.unit();
        Channel {
            name: Channel::part_name(devices[i].id, unit),
            unit: unit.into(),
        }
    });
    let mut wave = Waveform::new(channels.chain(control.iter().flat_map(Control::channels)));
    check_channel_names(&wave, !signal_probes.is_empty())?;
    let mut rows = Rows::new(size, step, &devices);
    rows.gauges = gauges;
    let mut source_warning = None;
    let mut probe_rows = Rows::new(size, step, &devices);
    probe_rows.gauges.clone_from(&rows.gauges);
    let mut probe_devices = devices.clone();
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
        update_resistances(&mut devices, &resistors, c, 0., None)?;
        hold_unknown_inverted_gates(&mut devices, c, &pending);
    }
    update_drives(&mut devices, &clocks, Sample::step(0., 0.));
    resolve_modes(
        &mut rows,
        &mut devices,
        Sample::step(0., 0.),
        step,
        control.as_ref(),
    )?;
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
    let mut left = vec![0.; size];
    let mut natural: Option<usize> = None;
    let mut damping_until = 0.;
    let commands = !rows.sources.is_empty() || !resistors.is_empty();
    let mut left_values = Vec::new();
    let mut restart_left = vec![0.; size];
    let mut merge_grid = false;
    let mut grid_rows = None;
    let mut observe_rows = None;
    let next_pwm_edge = |timers: &[(_, _, phase_shift_pwm::PhaseShiftPwm)]| {
        timers
            .iter()
            .map(|(_, _, timer)| timer.next_edge())
            .fold(f64::INFINITY, f64::min)
    };
    loop {
        if should_stop(time) {
            return Err(Error::new("simulationCanceled", "Simulation canceled"));
        }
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
        let mut switching = false;
        let mut control_changed = false;
        if boundary && let Some(c) = &mut control {
            if commands {
                c.copy_values(&mut left_values);
            }
            let read = read_for_devices(&devices, &rows.x);
            let probe_end = grid_time(tick + u64::from(on_grid));
            let mut probe = |c: &Control<'_>, output, start| {
                c.right_comparator_level(output, start, probe_end, &clocks, |at| {
                    probe_rows.solve(&devices, Sample::step(at, start), base_method, Some(c))?;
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
                    c.preserve_pwm_inputs(id, 0., 0., &read)?;
                }
                c.capture(0., 0., false, &read)?;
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
                        c.preserve_pwm_inputs(id, time, time - control_time, &read)?;
                    }
                }
                control_changed |= c.capture(time, time - control_time, time == stop, &read)?;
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
            for (id, output, timer) in &mut phase_shift {
                let at = timer.next_edge();
                if at <= time || same_clock_time(at, time) {
                    let command = timer.cycle_due(time).then(|| c.phase_shift_inputs(*output));
                    let gates = timer.advance(id, time, command)?;
                    control_changed |= c.set_phase_shift_outputs(*output, gates, time == stop);
                }
            }
            if latched {
                control_changed |=
                    c.capture_after_latch(time, time == stop, read_for_devices(&devices, &rows.x))?;
            }
            update_comparator_gates(&mut devices, c, time)?;
            let left = Some((control_time, left_values.as_slice()));
            switching |= update_resistances(&mut devices, &resistors, c, time, left)?;
            switching |= rows.source_steps(&devices, c, control_time, time, &left_values);
            c.clear_sensor_steps();
            control_time = time;
        }
        if let Some(i) = natural {
            devices[i].conducting ^= true;
        }
        if boundary || natural.is_some() {
            let drives = devices.iter().map(|d| d.driven).collect::<Vec<_>>();
            let reserved =
                next_discontinuity(time, &clocks, &physical, &switches, control.as_ref())
                    .min(next_pwm_edge(&phase_shift));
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
            // A control boundary has committed its right-side values. A
            // natural edge inside that interval still uses the endpoint
            // inputs from the advancing solve.
            let sample = Sample {
                interval_start: if boundary { time } else { control_time },
                ..Sample::step(time, time)
            };
            restart_left.copy_from_slice(&rows.x);
            let fallback = resolve_modes(&mut rows, &mut devices, sample, step, control.as_ref())?;
            let source_conflict = fallback
                && !rows.sources.is_empty()
                && probe_rows
                    .solve_instant(
                        &devices,
                        sample,
                        step * INSTANT_PROBE_FRACTION * STORAGE_PROBE_RATIO,
                        control.as_ref(),
                    )
                    .is_ok()
                && accept_source_conflicts(
                    &mut devices,
                    [&rows.x, &probe_rows.x],
                    time,
                    step,
                    &mut source_warning,
                );
            update_history(&mut devices, &rows.x, 0., base_method);
            if commands && let Some(c) = &mut control {
                c.note_sensor_steps(
                    read_for_devices(&devices, &restart_left),
                    read_for_devices(&devices, &rows.x),
                );
            }
            if damp
                && (time > 0.
                    || source_conflict
                    || devices
                        .iter()
                        .any(|d| matches!(d.kind, Kind::Nmos(_)) && d.driven))
            {
                damping_until = time + step;
            }
        }
        if (time == 0. && output_start == 0.)
            || left_recorded && (switching || natural.is_some() || control_changed)
        {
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
        let reserved = next_discontinuity(time, &clocks, &physical, &switches, control.as_ref())
            .min(next_pwm_edge(&phase_shift));
        let following = grid_time(tick + 1);
        let boundary_end = if merge_grid { following } else { grid }.min(stop);
        let mut end = if same_clock_time(boundary_end, reserved) {
            boundary_end
        } else {
            boundary_end.min(reserved)
        };
        if same_clock_time(end, stop) {
            end = stop;
        }
        // Preserve the display sample policy for a grid tick immediately
        // after a natural edge when nothing needs to evaluate at that tick.
        if can_merge
            && damp
            && natural.is_some()
            && end == grid
            && grid - time < step * 0.5
            && following <= reserved
            && following <= stop
        {
            merge_grid = true;
            end = following;
        }
        let (target, method) = if time < damping_until && !same_clock_time(time, damping_until) {
            // Keep damping for one integration step of elapsed time, even if
            // grid or control boundaries split it into smaller intervals.
            let limit = damping_until.min(time + step * 0.5);
            let target = if same_clock_time(limit, end) {
                end
            } else {
                end.min(limit)
            };
            (target, IntegrationMethod::BackwardEuler)
        } else {
            (end, base_method)
        };
        if target <= time {
            return Err(Error::new(
                "simulationFailed",
                format!("Non-advancing grid or control clock at {time} s"),
            ));
        }
        left.copy_from_slice(&rows.x);
        rows.solve(
            &devices,
            Sample::step(target, time),
            method,
            control.as_ref(),
        )?;
        let right_margin = |rows: &mut Rows, at, i: usize| {
            let sample = normalized_sample(Sample::step(at, time), step);
            rows.solve(&devices, sample, method, control.as_ref())?;
            probe_devices.clone_from_slice(&devices);
            update_history(&mut probe_devices, &rows.x, sample.h, method);
            // An unsolvable old mode cannot veto a transition. The
            // resolver still checks the proposed mode after the edge.
            Ok(instant(
                &mut probe_rows,
                &probe_devices,
                sample,
                step,
                control.as_ref(),
            )
            .map_or(f64::NEG_INFINITY, |_| {
                margin_residual(&probe_devices[i], &probe_rows.x).expect("passive junction")
            }))
        };
        let crossing = crossing(
            &mut rows,
            &devices,
            &left,
            time,
            target,
            method,
            control.as_ref(),
            right_margin,
        )?;
        let mut at = crossing.map_or(target, |(at, _)| at);
        if crossing.is_some() {
            rows.solve(&devices, Sample::step(at, time), method, control.as_ref())?;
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
                &left,
                time,
                time,
                at,
                method,
                true,
                &mut crossings,
                &mut differences,
            )?;
        }
        natural = crossing.filter(|(root, _)| *root == at).map(|(_, i)| i);
        if at != prior_endpoint
            || !crossings.is_empty()
                && control
                    .as_ref()
                    .is_some_and(Control::has_electrical_sensors)
        {
            rows.solve(&devices, Sample::step(at, time), method, control.as_ref())?;
        }
        let skipped_grid = merge_grid && at > grid && !same_clock_time(at, grid);
        if skipped_grid && time < grid && record(tick, grid) {
            // The grid can be crossed before the merge ends. Solve the output
            // sample from the left history before committing the accepted step.
            let grid_rows = grid_rows.get_or_insert_with(|| {
                let mut scratch = Rows::new(size, step, &devices);
                scratch.gauges.clone_from(&rows.gauges);
                scratch
            });
            grid_rows.solve(&devices, Sample::step(grid, time), method, control.as_ref())?;
            push_row(
                &mut wave,
                &devices,
                &probes,
                control.as_ref(),
                grid,
                &grid_rows.x,
            )?;
        }
        let closes = !crossings.is_empty() || at == end || same_clock_time(at, grid);
        if observing && let Some(c) = &mut control {
            let observe_rows = observe_rows.get_or_insert_with(|| {
                let mut scratch = Rows::new(size, step, &devices);
                scratch.gauges.clone_from(&rows.gauges);
                scratch
            });
            observe_interval(
                c,
                trial.as_mut(),
                &mut differences,
                &devices,
                &mut clocks,
                &physical,
                observe_rows,
                &mut probe_rows,
                &left,
                &rows.x,
                control_time,
                time,
                at,
                closes,
                method,
                &mut crossings,
                &probes,
                stride.is_none().then_some(output_start),
                &mut wave,
            )?;
        }
        let accepted = normalized_sample(Sample::step(at, time), step);
        update_history(&mut devices, &rows.x, accepted.h, method);
        if merge_grid
            && (at == end
                || same_clock_time(at, damping_until)
                || natural.is_some()
                || !crossings.is_empty())
        {
            merge_grid = false;
            tick += u64::from(skipped_grid);
        }
        time = at;
        boundary = closes;
    }
    let mut warnings = source_paths(&devices, step);
    warnings.extend(source_warning);
    Ok((wave, warnings, integration))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejected_cllc_crossings_do_not_fragment_the_grid() {
        let circuit = Document::from_bytes(include_bytes!(
            "../../../../tools/verify/psim/cllc-reference-open.litzsim"
        ))
        .unwrap();
        // The circuit has 300,000 grid steps. Allow extra intervals for
        // switching and damping without allowing repeated rejected roots.
        let mut intervals = 0;
        let (wave, _, _) = simulate_with_details(&circuit, |_| {
            intervals += 1;
            intervals > 310_000
        })
        .expect("CLLC must finish within the grid and switching interval budget");
        assert_eq!(wave.rows().last().unwrap()[0], 0.003);
    }

    #[test]
    fn ramp_driven_diode_conducts_in_the_first_step() {
        let mut input: serde_json::Value = serde_json::from_str(r#"{
            "version": 19,
            "layout": {},
            "simulation": {"timeStep_s": 5e-6, "stopTime_s": 0.0003},
            "parts": {
                "G": {"type": "ground", "parameters": {}},
                "Ramp": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 100000, "finalValue": 50}},
                "S": {"type": "signalVoltage", "parameters": {}, "record": {"voltage": true}},
                "Rs": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                "D": {"type": "diode", "parameters": {}, "record": {"current": true}},
                "C": {"type": "capacitor", "parameters": {"capacitance_F": 2.2e-6, "esr_ohm": 0.05, "initialVoltage_V": 0}, "record": {"voltage": true}},
                "R": {"type": "resistor", "parameters": {"resistance_ohm": 400}}
            },
            "nets": {
                "cmd": ["Ramp.out", "S.in"],
                "in": ["S.p", "Rs.p"],
                "diodeIn": ["Rs.n", "D.a"],
                "load": ["D.k", "C.p", "R.p"],
                "gnd": ["G.ref", "S.n", "C.n", "R.n"]
            }
        }"#).unwrap();
        let run = |input: &serde_json::Value| {
            let circuit = Document::from_bytes(input.to_string().as_bytes()).unwrap();
            super::super::simulate(&circuit, || false).unwrap()
        };
        let coarse = run(&input);
        let first_grid = coarse
            .rows()
            .rfind(|row| same_clock_time(row[0], 5e-6))
            .unwrap();
        assert!((first_grid[1] - 0.33021).abs() < 1e-4);
        assert!(
            first_grid[2] > 0.16,
            "first-grid diode current {first_grid:?}"
        );

        input["simulation"]["timeStep_s"] = serde_json::json!(5e-8);
        let fine = run(&input);
        let peak = |wave: &Waveform| wave.rows().map(|row| row[2]).fold(0., f64::max);
        let coarse_peak = peak(&coarse);
        let fine_peak = peak(&fine);
        assert!((coarse_peak - 0.29372).abs() < 5e-5, "peak {coarse_peak}");
        assert!(
            (coarse_peak - fine_peak).abs() < 5e-5,
            "coarse {coarse_peak}, fine {fine_peak}"
        );
    }

    #[test]
    fn signal_current_splits_an_off_grid_step_and_keeps_branch_direction() {
        let circuit = Document::from_bytes(br#"{
            "version": 19,
            "simulation": {"timeStep_s": 0.001, "stopTime_s": 0.003},
            "layout": {},
            "parts": {
                "S": {"type": "step", "parameters": {"stepTime_s": 0.00125, "before": 0.5, "after": -1}},
                "G1": {"type": "gain", "parameters": {"gain": 2}},
                "I1": {"type": "signalCurrent", "parameters": {}, "record": {"voltage": true, "current": true}},
                "R1": {"type": "resistor", "parameters": {"resistance_ohm": 10}, "record": {"voltage": true}},
                "GND": {"type": "ground", "parameters": {}}
            },
            "nets": {
                "step": ["S.out", "G1.in"],
                "command": ["G1.out", "I1.in"],
                "output": ["I1.n", "R1.p"],
                "ground": ["I1.p", "R1.n", "GND.ref"]
            }
        }"#).unwrap();
        let wave = super::super::simulate(&circuit, || false).unwrap();
        let columns = wave
            .channels()
            .iter()
            .map(|channel| channel.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(columns, ["time", "I1_V", "I1_A", "R1_V"]);
        let edge: Vec<_> = wave.rows().filter(|row| row[0] == 0.00125).collect();
        assert_eq!(
            edge,
            [&[0.00125, -10., 1., 10.], &[0.00125, 20., -2., -20.]]
        );
    }

    #[test]
    fn signal_voltage_evaluates_a_ramp_at_the_integration_endpoint() {
        let circuit = Document::from_bytes(br#"{
            "version": 19,
            "simulation": {"timeStep_s": 0.001, "stopTime_s": 0.003},
            "layout": {},
            "parts": {
                "RAMP": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 500, "finalValue": 2}},
                "V1": {"type": "signalVoltage", "parameters": {"gain": 2}, "record": {"voltage": true}},
                "R1": {"type": "resistor", "parameters": {"resistance_ohm": 10}},
                "C1": {"type": "capacitor", "parameters": {"capacitance_F": 0.0001, "initialVoltage_V": 0, "esr_ohm": 0}, "record": {"voltage": true}},
                "GND": {"type": "ground", "parameters": {}}
            },
            "nets": {
                "command": ["RAMP.out", "V1.in"],
                "drive": ["V1.p", "R1.p"],
                "output": ["R1.n", "C1.p"],
                "ground": ["V1.n", "C1.n", "GND.ref"]
            }
        }"#).unwrap();
        let wave = super::super::simulate(&circuit, || false).unwrap();
        let rows = wave
            .rows()
            .filter(|row| row[0] <= 0.002)
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1][2], 1.);
        assert!((rows[1][1] - 1. / 3.).abs() < 1e-14);
    }

    #[test]
    fn only_a_command_step_damps_a_neighbouring_rc() {
        // A 1 ohm, 100 uF RC shares only ground with a signal source or a
        // variable resistor commanded by 1 + the RC's sensed voltage, a ramp
        // or a step. Only the step restarts and damps the integration.
        let run = |signal: Option<&serde_json::Value>, load: &str| {
            let mut input = serde_json::json!({
                "version": 19,
                "layout": {},
                "simulation": {"timeStep_s": 5e-5, "stopTime_s": 3e-4},
                "parts": {
                    "G": {"type": "ground", "parameters": {}},
                    "V0": {"type": "dc", "parameters": {"voltage_V": 1}},
                    "R0": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                    "C0": {"type": "capacitor", "parameters": {"capacitance_F": 1e-4, "esr_ohm": 0, "initialVoltage_V": 0}, "record": {"voltage": true}},
                    "VS": {"type": "voltageSensor", "parameters": {"gain": 1}},
                    "CMD": {"type": "mathFunction", "parameters": {"inputCount": 1, "expression": "1 + x1"}},
                    "LOAD": {"type": load, "parameters": if load == "variableResistor" { serde_json::json!({}) } else { serde_json::json!({"gain": 1}) }},
                    "R1": {"type": "resistor", "parameters": {"resistance_ohm": 1}}
                },
                "nets": {
                    "in": ["V0.p", "R0.p"],
                    "rc": ["R0.n", "C0.p", "VS.p"],
                    "load": ["LOAD.p", "R1.p"],
                    "gnd": ["G.ref", "V0.n", "C0.n", "VS.n", "LOAD.n", "R1.n"]
                }
            });
            let pin = if load == "variableResistor" {
                "LOAD.r"
            } else {
                "LOAD.in"
            };
            input["nets"]["command"] = serde_json::json!(["CMD.out", pin]);
            input["nets"]["signal"] = serde_json::json!(match signal {
                Some(signal) => {
                    input["parts"]["SIG"] = signal.clone();
                    ["SIG.out", "CMD.in1"]
                }
                None => ["VS.out", "CMD.in1"],
            });
            let circuit = Document::from_bytes(input.to_string().as_bytes()).unwrap();
            let wave = super::super::simulate(&circuit, || false).unwrap();
            [1e-4, 1.5e-4, 3e-4].map(|at| {
                wave.rows()
                    .filter(|row| same_clock_time(row[0], at))
                    .last()
                    .unwrap()[1]
            })
        };
        let ramp = serde_json::json!({"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 1e4, "finalValue": 10}});
        let step = serde_json::json!({"type": "step", "parameters": {"stepTime_s": 1e-4, "before": 0, "after": 1}});
        // Trapezoidal 1 - 0.6^k at k steps, then a backward Euler step of
        // two halves from 100 us.
        let trapezoidal = [0.64, 0.784, 0.953344];
        for load in ["signalVoltage", "signalCurrent", "variableResistor"] {
            for signal in [None, Some(&ramp)] {
                let values = run(signal, load);
                for (value, expected) in values.iter().zip(trapezoidal) {
                    assert!(
                        (value - expected).abs() < 1e-12,
                        "{load} {signal:?}: {values:?}"
                    );
                }
            }
            let values = run(Some(&step), load);
            assert!(
                (values[1] - 0.7696).abs() < 1e-12,
                "{load} step: {values:?}"
            );
        }
    }

    #[test]
    fn steps_seen_after_their_instant_still_damp() {
        // 50 us steps. Each command steps between two control boundaries:
        // a step at 120 us read by a variable resistor at 150 us, a voltage
        // step at 100 us passed on by a sensor, a sign() crossing of a
        // sensed ramp and an atan2 wrap of one. The 150 us boundary must
        // restart and damp.
        let run = |parts: serde_json::Value, nets: serde_json::Value| {
            let mut input = serde_json::json!({
                "version": 19,
                "layout": {},
                "simulation": {"timeStep_s": 5e-5, "stopTime_s": 4e-4},
                "parts": {"G": {"type": "ground", "parameters": {}}},
                "nets": nets
            });
            input["parts"]
                .as_object_mut()
                .unwrap()
                .extend(parts.as_object().unwrap().clone());
            let circuit = Document::from_bytes(input.to_string().as_bytes()).unwrap();
            super::super::simulate(&circuit, || false).unwrap()
        };
        let capacitor = |esr: f64| serde_json::json!({"type": "capacitor", "parameters": {"capacitance_F": 1e-4, "initialVoltage_V": 0, "esr_ohm": esr}, "record": {"current": true}});
        // Rows after the 150 us boundary: its right limit, then the grid.
        let after = |wave: &Waveform| {
            let rows = wave.rows().collect::<Vec<_>>();
            let start = rows
                .iter()
                .rposition(|row| same_clock_time(row[0], 1.5e-4))
                .unwrap();
            rows[start..]
                .iter()
                .map(|row| row.to_vec())
                .collect::<Vec<_>>()
        };

        let resistor = run(
            serde_json::json!({
                "ST": {"type": "step", "parameters": {"stepTime_s": 1.2e-4, "before": 1, "after": 0.01}},
                "V1": {"type": "dc", "parameters": {"voltage_V": 1}},
                "VR": {"type": "variableResistor", "parameters": {}},
                "C1": capacitor(0.)
            }),
            serde_json::json!({
                "r": ["ST.out", "VR.r"],
                "a": ["V1.p", "VR.p"],
                "b": ["VR.n", "C1.p"],
                "g": ["G.ref", "V1.n", "C1.n"]
            }),
        );
        let rows = after(&resistor);
        // 0.784 V across 0.01 ohm at the boundary, then damped ripple.
        assert!((rows[0][1] - 21.6).abs() < 1e-9, "{rows:?}");
        assert!(rows[1..].iter().all(|row| row[1].abs() < 0.04), "{rows:?}");

        let sensed = |esr, function: Option<(&str, f64, f64)>| {
            let mut parts = serde_json::json!({
                "ST": {"type": "step", "parameters": {"stepTime_s": 1e-4, "before": 0, "after": 1}},
                "S1": {"type": "signalVoltage", "parameters": {"gain": 1}},
                "R1": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                "VS": {"type": "voltageSensor", "parameters": {"gain": 1}},
                "K": {"type": "gain", "parameters": {"gain": 1}},
                "S2": {"type": "signalVoltage", "parameters": {"gain": 1}, "record": {"voltage": true}},
                "C1": capacitor(esr)
            });
            if let Some((expression, slope, end)) = function {
                // The sensor reads a ramp instead of the step.
                parts["ST"] = serde_json::json!({"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": slope, "finalValue": end}});
                parts["K"] = serde_json::json!({"type": "mathFunction", "parameters": {"inputCount": 1, "expression": expression}});
            }
            let gain_in = if function.is_some() { "K.in1" } else { "K.in" };
            let wave = run(
                parts,
                serde_json::json!({
                    "cmd": ["ST.out", "S1.in"],
                    "a": ["S1.p", "R1.p", "VS.p"],
                    "sense": ["VS.out", gain_in],
                    "cmd2": ["K.out", "S2.in"],
                    "b": ["S2.p", "C1.p"],
                    "g": ["G.ref", "S1.n", "R1.n", "VS.n", "S2.n", "C1.n"]
                }),
            );
            after(&wave)
        };
        // The ramp crosses 1.225 V at 122.5 us.
        for rows in [
            sensed(0., None),
            sensed(0., Some(("(1+sign(x1-1.225))/2", 1e4, 10.))),
        ] {
            // Channels: time, C1_A, S2_V. The source steps to 1 V at the
            // boundary and the capacitor current settles to zero.
            assert!((rows[0][2] - 1.).abs() < 1e-12, "{rows:?}");
            assert!(rows[0][1] > 1e3, "{rows:?}");
            assert!(rows[1..].iter().all(|row| row[1] == 0.), "{rows:?}");
        }
        let rows = sensed(0.01, None);
        assert!((rows[0][2] - 1.).abs() < 1e-12, "{rows:?}");
        assert!((rows[0][1] - 100.).abs() < 1e-9, "{rows:?}");
        assert!(rows[1..].iter().all(|row| row[1].abs() < 0.15), "{rows:?}");
        // The ramp passes pi at 125.7 us and stops at 150 us: the angle
        // wraps from +1 to -1.
        let rows = sensed(0.01, Some(("atan2(sin(x1),cos(x1))/pi", 2.5e4, 3.75)));
        let wrapped = (3.75 - std::f64::consts::TAU) / std::f64::consts::PI;
        assert!((rows[0][2] - wrapped).abs() < 1e-12, "{rows:?}");
        assert!(rows[1..].iter().all(|row| row[1].abs() < 0.25), "{rows:?}");
    }

    #[test]
    fn a_sensed_limiter_matches_the_direct_ramp_one_interval_later() {
        // A limiter's kink is continuous: read through a sensor it must not
        // damp, and so repeats the waveform of the ramp wired straight to
        // it, delayed by the sensor's one step.
        let run = |sensed: bool| {
            let mut circuit = serde_json::json!({
                "version": 19,
                "layout": {},
                "simulation": {"timeStep_s": 5e-5, "stopTime_s": 4.5e-4},
                "parts": {
                    "G": {"type": "ground", "parameters": {}},
                    "RA": {"type": "ramp", "parameters": {"startTime_s": 0, "slope_per_s": 1e4, "finalValue": 10}},
                    "S1": {"type": "signalVoltage", "parameters": {"gain": 1}},
                    "R1": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                    "VS": {"type": "voltageSensor", "parameters": {"gain": 1}},
                    "K": {"type": "limiter", "parameters": {"min": 0, "max": 1.225}},
                    "S2": {"type": "signalVoltage", "parameters": {"gain": 1}, "record": {"voltage": true}},
                    "C1": {"type": "capacitor", "parameters": {"capacitance_F": 1e-4, "initialVoltage_V": 0, "esr_ohm": 0.01}, "record": {"current": true}}
                },
                "nets": {
                    "cmd": ["RA.out", "S1.in"],
                    "a": ["S1.p", "R1.p", "VS.p"],
                    "cmd2": ["K.out", "S2.in"],
                    "b": ["S2.p", "C1.p"],
                    "g": ["G.ref", "S1.n", "R1.n", "VS.n", "S2.n", "C1.n"]
                }
            });
            let nets = circuit["nets"].as_object_mut().unwrap();
            if sensed {
                nets.insert("limit".into(), serde_json::json!(["VS.out", "K.in"]));
            } else {
                nets["cmd"] = serde_json::json!(["RA.out", "S1.in", "K.in"]);
            }
            let circuit = Document::from_bytes(circuit.to_string().as_bytes()).unwrap();
            let wave = super::super::simulate(&circuit, || false).unwrap();
            // The last row at each grid time.
            let mut grid = Vec::<Vec<f64>>::new();
            for row in wave.rows() {
                match grid.last_mut() {
                    Some(last) if same_clock_time(last[0], row[0]) => *last = row.to_vec(),
                    _ => grid.push(row.to_vec()),
                }
            }
            grid
        };
        let (direct, sensed) = (run(false), run(true));
        // Channels: time, C1_A, S2_V. The limit is reached at 150 us and
        // the stiff capacitor current rings at the trapezoidal factor.
        assert!((direct[3][1] - 0.728835).abs() < 1e-6, "{direct:?}");
        assert!((direct[4][1] + 0.672771).abs() < 1e-6, "{direct:?}");
        assert_eq!(sensed.len(), direct.len());
        for (sensed, direct) in sensed[1..].iter().zip(&direct) {
            assert!(same_clock_time(sensed[0] - 5e-5, direct[0]));
            assert_eq!(sensed[1..], direct[1..]);
        }
    }

    #[test]
    fn ideal_current_source_has_one_inductor_impulse_with_a_series_ammeter() {
        let circuit = Document::from_bytes(br#"{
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
        }"#).unwrap();
        let (wave, warnings, _) = simulate(&circuit, |_| false).unwrap();
        let pulses = wave
            .rows()
            .filter(|row| row[2].abs() > 1e-10)
            .collect::<Vec<_>>();
        assert_eq!(pulses.len(), 5);
        for (row, (time, sign)) in pulses.iter().zip([
            (0., 1.),
            (0.00035, -1.),
            (0.0005, 1.),
            (0.00085, -1.),
            (0.001, 1.),
        ]) {
            assert!(same_clock_time(row[0], time));
            assert!((row[2] - sign * 40_000.).abs() < 1e-8);
            assert_eq!(row[3], if sign > 0. { 0.4 } else { 0. });
        }
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, "sourceStorageConflict");
        assert_eq!(warnings[0].part_ids, ["L1"]);
        assert!(warnings[0].message.contains("at 0 s"));
    }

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
            let mut rows = Rows::new(2, 0.25, &devices);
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
                rows.solve(&devices, sample, method, None).unwrap();
                expected *= match method {
                    IntegrationMethod::BackwardEuler => 1. / (1. + sample.h),
                    IntegrationMethod::Trapezoidal => (1. - sample.h / 2.) / (1. + sample.h / 2.),
                };
                assert!((rows.x[0] - expected).abs() < 1e-14);
                update_history(&mut devices, &rows.x, sample.h, method);
                time = target;
            }
            // Held capacitor plus one positive-width factor for both methods.
            assert_eq!(rows.factors.len(), 2);
        }
    }
}
