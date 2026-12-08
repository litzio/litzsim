//! Finite-resistance transient switching with binary64 MNA.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const SWITCH_ON_OHMS: f64 = 10e-6;
const SWITCH_OFF_OHMS: f64 = 10e6;
const MARGIN_FLOOR: f64 = -1e-10;
const ROOT_STEP_FRACTION: f64 = 1e-3;
const FACTOR_CACHE_SIZE: usize = 32;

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

    fn source_changed(&self, devices: &[Device], control: &Control) -> bool {
        self.sources.iter().any(|&i| {
            let d = &devices[i];
            let Kind::SignalSource { input, gain, .. } = d.kind else {
                unreachable!()
            };
            self.b[d.branch()] != gain * control.signal_value(input)
        })
    }

    fn solve(
        &mut self,
        devices: &[Device],
        sample: Sample,
        method: IntegrationMethod,
        control: Option<&Control>,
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
        let left_endpoint = sample.time > sample.interval_start;
        if left_endpoint && !self.sources.is_empty() {
            control
                .expect("compiled source inputs")
                .source_endpoint(sample.time, &mut self.source_values);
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
    step: f64,
    control: Option<&Control>,
) -> Result<bool, Error> {
    let be = IntegrationMethod::BackwardEuler;
    rows.solve(devices, Sample::step(at, at), be, control)
        .map(|_| false)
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
                be,
                control,
            )
            .map(|_| true)
        })
}

// Recognize direct connections with an imposed storage state. A current
// source and inductor must share a node with only those two conducting ports.
fn source_storage_pairs(devices: &[Device], sources: &[usize]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for &source in sources {
        let s = &devices[source];
        let Kind::SignalSource { voltage, .. } = s.kind else {
            unreachable!()
        };
        for (index, d) in devices.iter().enumerate() {
            let Some(storage) = d.storage() else { continue };
            let constrained = match storage.variable {
                Variable::Voltage if voltage && d.series_resistance == 0. => {
                    (s.p, s.n) == (d.p, d.n) || (s.n, s.p) == (d.p, d.n)
                }
                Variable::Current if !voltage => [s.p, s.n].into_iter().flatten().any(|node| {
                    let node = Some(node);
                    (d.p == node || d.n == node)
                        && devices.iter().enumerate().all(|(other, branch)| {
                            other == source
                                || other == index
                                || matches!(branch.kind, Kind::Voltmeter)
                                || (branch.p != node
                                    && branch.n != node
                                    && branch
                                        .transformer()
                                        .is_none_or(|(p, n, _)| p != node && n != node))
                        })
                }),
                _ => false,
            };
            if constrained {
                pairs.push((source, index));
            }
        }
    }
    pairs
}

fn accept_source_conflicts(
    devices: &mut [Device],
    pairs: &[(usize, usize)],
    solution: &[f64],
    at: f64,
    step: f64,
    warning: &mut Option<Warning>,
) -> bool {
    let mut conflict = false;
    for &(source, index) in pairs {
        let source_id = devices[source].id;
        let d = &mut devices[index];
        let mut storage = d.storage().expect("paired storage");
        let now = match storage.variable {
            Variable::Current => solution[d.branch()],
            Variable::Voltage => d.voltage(solution),
        };
        let tolerance = 64. * f64::EPSILON * now.abs().max(storage.state.abs()).max(1.);
        if (now - storage.state).abs() <= tolerance {
            continue;
        }
        conflict = true;
        let (source_kind, quantity, part_kind, peak) = match storage.variable {
            Variable::Current => {
                // The ideal series source fixes the right-limit current.
                // Accept it at the impulse so the outgoing BE interval does
                // not integrate the same current jump a second time.
                storage.state = now;
                d.kind = Kind::Storage(storage);
                ("Current", "current", "inductor", "voltage")
            }
            Variable::Voltage => ("Voltage", "voltage", "capacitor", "current"),
        };
        warning.get_or_insert_with(|| Warning {
            code: "sourceStorageConflict".into(),
            message: format!("{source_kind} source {source_id} forces a discontinuous {quantity} in {part_kind} {} at {at} s. The {part_kind} {peak} peak depends on the time step.", d.id),
            part_ids: vec![source_id.into(), d.id.into()],
            time_constant_s: 0.,
            time_step_s: step,
        });
    }
    conflict
}

fn resolve_modes(
    rows: &mut Rows,
    devices: &mut [Device],
    at: f64,
    step: f64,
    control: Option<&Control>,
) -> Result<bool, Error> {
    let fallback = instant(rows, devices, at, step, control)?;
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
        let fallback = instant(rows, devices, at, step, control)?;
        if passive
            .iter()
            .all(|&i| !invalid_margin(&devices[i], &rows.x))
        {
            return Ok(fallback);
        }
    }
    let mut error = Error::new(
        "simulationFailed",
        format!("Switch mode iteration limit at {at} s"),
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

/// Localize each bracketed loss of a mode and take the earliest crossing.
/// Trial solves keep the original left storage and its slopes.
fn crossing(
    rows: &mut Rows,
    devices: &[Device],
    left: &[f64],
    start: f64,
    end: f64,
    method: IntegrationMethod,
    control: Option<&Control>,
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
    for (i, after) in candidates {
        let device = &devices[i];
        let before = margin(device, left).expect("passive junction");
        let width = (rows.step * ROOT_STEP_FRACTION).min((end - start) / 16.);
        let (hi, _) = bracket_root(
            start,
            end,
            before - MARGIN_FLOOR,
            after - MARGIN_FLOOR,
            width,
            |at| {
                rows.solve(devices, Sample::step(at, start), method, control)?;
                Ok(margin(device, &rows.x).expect("passive junction") - MARGIN_FLOOR)
            },
        )?;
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
    left: &[f64],
    start: f64,
    end: f64,
    method: IntegrationMethod,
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
                rows.solve(devices, Sample::step(at, start), method, Some(control))?;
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
    check_channel_names(&wave, !signal_probes.is_empty())?;
    let mut rows = Rows::new(size, step, &devices);
    rows.gauges = floating_references(&devices, size);
    let storage_pairs = source_storage_pairs(&devices, &rows.sources);
    let mut source_warning = None;
    let mut probe_rows = Rows::new(size, step, &devices);
    probe_rows.gauges.clone_from(&rows.gauges);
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
    resolve_modes(&mut rows, &mut devices, 0., step, control.as_ref())?;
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
    let mut merge_grid = false;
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
            switching |= update_resistances(&mut devices, &resistors, c, time, false)?;
            switching |= rows.source_changed(&devices, c);
            control_time = time;
        }
        if let Some(i) = natural {
            devices[i].conducting ^= true;
        }
        if boundary || natural.is_some() {
            let drives = devices.iter().map(|d| d.driven).collect::<Vec<_>>();
            let reserved =
                next_discontinuity(time, &clocks, &use_clock, &switches, control.as_ref())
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
            let fallback = resolve_modes(&mut rows, &mut devices, time, step, control.as_ref())?;
            let source_conflict = fallback
                && accept_source_conflicts(
                    &mut devices,
                    &storage_pairs,
                    &rows.x,
                    time,
                    step,
                    &mut source_warning,
                );
            update_history(&mut devices, &rows.x, 0., base_method);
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
            .min(next_pwm_edge(&phase_shift))
            .min(
                control
                    .as_ref()
                    .map_or(f64::INFINITY, |c| c.next_event(time, false)),
            );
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
        let crossing = crossing(
            &mut rows,
            &devices,
            &left,
            time,
            target,
            method,
            control.as_ref(),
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
                at,
                method,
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
        let accepted = normalized_sample(Sample::step(at, time), step);
        update_history(&mut devices, &rows.x, accepted.h, method);
        if merge_grid
            && (at == end
                || same_clock_time(at, damping_until)
                || natural.is_some()
                || !crossings.is_empty())
        {
            merge_grid = false;
            if at > grid && !same_clock_time(at, grid) {
                // This display-only value never feeds the control or history.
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
        }
        time = at;
        boundary = !crossings.is_empty() || at == end || same_clock_time(at, grid);
    }
    let mut warnings = source_paths(&devices, step);
    warnings.extend(source_warning);
    Ok((wave, warnings, integration))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_current_splits_an_off_grid_step_and_keeps_branch_direction() {
        let circuit = Document::from_bytes(br#"{
            "version": 16,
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
        let error = super::super::simulate_exact(&circuit, false, |_| false).unwrap_err();
        assert!(
            error
                .message
                .contains("signalCurrent is supported only by the default")
        );
    }

    #[test]
    fn signal_voltage_evaluates_a_ramp_at_the_integration_endpoint() {
        let circuit = Document::from_bytes(br#"{
            "version": 16,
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
    fn ideal_current_source_has_one_inductor_impulse_per_discontinuity() {
        let circuit = Document::from_bytes(br#"{
            "version": 16,
            "simulation": {"timeStep_s": 0.0001, "stopTime_s": 0.001},
            "parts": {
                "PWM1": {"type": "pwm", "parameters": {"frequency_Hz": 2000, "duty": 0.7}},
                "I1": {"type": "signalCurrent", "parameters": {"gain": 0.4}},
                "L1": {"type": "inductor", "parameters": {"inductance_H": 0.001, "initialCurrent_A": 0},
                    "record": {"voltage": true, "current": true}},
                "GND": {"type": "ground", "parameters": {}}
            },
            "nets": {
                "command": ["PWM1.out", "I1.in"],
                "output": ["I1.n", "L1.p"],
                "ref": ["I1.p", "L1.n", "GND.ref"]
            },
            "layout": {}
        }"#).unwrap();
        let (wave, warnings, _) = simulate(&circuit, |_| false).unwrap();
        let pulses = wave
            .rows()
            .filter(|row| row[1].abs() > 1e-10)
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
            assert!((row[1] - sign * 40_000.).abs() < 1e-8);
            assert_eq!(row[2], if sign > 0. { 0.4 } else { 0. });
        }
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, "sourceStorageConflict");
        assert_eq!(warnings[0].part_ids, ["I1", "L1"]);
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
