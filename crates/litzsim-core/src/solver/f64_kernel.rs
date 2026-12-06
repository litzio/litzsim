//! Independent binary64 trapezoidal experiment. Trial solves never commit storage.
use super::cutsets::bounds::{Bound, BoundedFactors};
use super::*;
use constitutive::Scalar;

struct Matrix {
    a: Vec<Vec<f64>>,
    b: Vec<f64>,
    factors: factor::Cache,
}

impl constitutive::Matrix for Matrix {
    type Value = f64;

    fn add(&mut self, i: Node, j: Node, value: f64) {
        if let (Some(i), Some(j)) = (i, j) {
            self.a[i][j] += value;
        }
    }

    fn rhs(&mut self, i: usize, value: f64) {
        self.b[i] = value;
    }
}

impl Matrix {
    fn new(size: usize, step: f64) -> Self {
        Self {
            a: vec![vec![0.; size]; size],
            b: vec![0.; size],
            factors: factor::Cache::with_step(step),
        }
    }

    fn stamp(&mut self, devices: &[Device], sample: Sample) {
        self.b.fill(0.);
        for row in &mut self.a {
            row.fill(0.);
        }
        for device in devices {
            constitutive::assemble(self, device, sample);
        }
    }

    fn solve(&mut self, devices: &[Device], sample: Sample, step: f64) -> Option<&[f64]> {
        self.stamp(devices, sample);
        // Each common-mode translation has a redundant sum of KCL rows.
        // Anchor one node in each floating component without changing port drops.
        for i in gauge_anchors(devices, self.b.len()) {
            self.a[i][i] += 1.;
        }
        if sample.h == 0. {
            self.b = instant(&self.a, &self.b, devices, sample.time, step)?;
        } else {
            let mut search = audit::Search::new(None, audit::Phase::Trial);
            self.factors
                .solve(devices, sample, &mut self.a, &mut self.b, &mut search)
                .ok()?;
        }
        self.b.iter().all(|v| v.is_finite()).then_some(&self.b)
    }
}

fn gauge_anchors(devices: &[Device], size: usize) -> impl Iterator<Item = usize> {
    let nodes = devices.iter().find_map(|d| d.branch).unwrap_or(size);
    let roots = transformer::gauge_components(devices, nodes);
    (0..nodes).filter(move |&i| roots[i] == i && i != roots[nodes])
}

struct IntervalRows(Vec<Vec<Bound>>);

impl constitutive::Matrix for IntervalRows {
    type Value = Bound;

    fn add(&mut self, i: Node, j: Node, value: Bound) {
        if let (Some(i), Some(j)) = (i, j) {
            self.0[i][j] = self.0[i][j] + value;
        }
    }

    fn rhs(&mut self, i: usize, value: Bound) {
        let n = self.0.len();
        self.0[i][n] = value;
    }
}

fn probe_bounds(devices: &[Device], size: usize, sample: Sample) -> Option<Vec<Bound>> {
    let mut rows = IntervalRows(vec![vec![Bound::raw(0.); size + 1]; size]);
    for d in devices {
        constitutive::assemble(&mut rows, d, sample);
    }
    for i in gauge_anchors(devices, size) {
        rows.0[i][i] = rows.0[i][i] + Bound::raw(1.);
    }
    BoundedFactors::build(&rows.0).ok()?.apply(&rows.0).ok()
}

// At a zero-width boundary use A x = b and its time derivative. This supplies
// the right derivative of the storage histories even if A alone is singular.
// Derivative coordinates are scaled by the nominal step and eliminated first.
fn instant(
    a: &[Vec<f64>],
    b: &[f64],
    devices: &[Device],
    time: f64,
    step: f64,
) -> Option<Vec<f64>> {
    let n = b.len();
    let mut rows = vec![vec![0.; 2 * n + 1]; 2 * n];
    for i in 0..n {
        rows[i][n..2 * n].copy_from_slice(&a[i]);
        rows[i][2 * n] = b[i];
        rows[n + i][..n].copy_from_slice(&a[i]);
    }
    for d in devices {
        let row = match d.kind {
            Kind::Storage(_) | Kind::Sine(..) => &mut rows[n + d.branch()],
            _ => continue,
        };
        match d.kind {
            Kind::Storage(s) if s.variable == Variable::Current => {
                if let Some(p) = d.p {
                    row[n + p] -= step / s.scale;
                }
                if let Some(m) = d.n {
                    row[n + m] += step / s.scale;
                }
            }
            Kind::Storage(s) => row[n + d.branch()] -= step / s.scale,
            Kind::Sine(amplitude, frequency) => {
                let omega = std::f64::consts::TAU * frequency;
                row[2 * n] = step * amplitude * omega * (omega * time).cos();
            }
            _ => unreachable!(),
        }
    }
    let epsilon = 64. * f64::EPSILON;
    for row in &mut rows {
        let scale = row[..2 * n].iter().map(|v| v.abs()).fold(0., f64::max);
        if scale > 0. {
            for value in row {
                *value /= scale;
            }
        }
    }
    let tolerance = epsilon * rows.iter().map(|r| r[2 * n].abs()).fold(1., f64::max);
    let mut pivots = Vec::new();
    for column in 0..2 * n {
        let rank = pivots.len();
        let pivot = (rank..rows.len())
            .max_by(|&i, &j| rows[i][column].abs().total_cmp(&rows[j][column].abs()))?;
        if rows[pivot][column].abs() <= epsilon {
            continue;
        }
        rows.swap(rank, pivot);
        let divisor = rows[rank][column];
        for v in &mut rows[rank] {
            *v /= divisor;
        }
        for i in 0..rows.len() {
            if i == rank {
                continue;
            }
            let scale = rows[i][column];
            if scale == 0. {
                continue;
            }
            for j in 0..=2 * n {
                rows[i][j] -= scale * rows[rank][j];
            }
        }
        pivots.push(column);
    }
    if rows[pivots.len()..]
        .iter()
        .any(|r| r[2 * n].abs() > tolerance)
    {
        return None;
    }
    let mut x = vec![0.; n];
    for (i, value) in x.iter_mut().enumerate() {
        let row = &rows[pivots.binary_search(&(n + i)).ok()?];
        if (0..n).any(|j| pivots.binary_search(&j).is_err() && row[j].abs() > epsilon) {
            return None;
        }
        *value = row[2 * n];
    }
    Some(x)
}

fn margin(d: &Device, x: &[f64]) -> f64 {
    let sign = switch_sign(d).expect("passive rectifier");
    if d.conducting {
        sign * x[d.branch()]
    } else {
        -sign * d.voltage(x)
    }
}

// The band separates binary64 roundoff from a resolvable sign. It does not
// change the companion equations or clip any recorded current or voltage.
fn band(x: &[f64]) -> f64 {
    128. * f64::EPSILON * x.iter().map(|v| v.abs()).fold(1., f64::max)
}

fn passive<'a, 'd>(devices: &'a [Device<'d>]) -> impl Iterator<Item = (usize, &'a Device<'d>)> {
    devices
        .iter()
        .enumerate()
        .filter(|(_, d)| switch_sign(d).is_some())
}

fn save_storage(devices: &mut [Device], x: &[f64], h: f64) {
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

fn failure(time: f64, reason: &str, devices: &[Device]) -> Error {
    let parts = passive(devices)
        .map(|(_, d)| d.id)
        .collect::<Vec<_>>()
        .join(", ");
    Error::new(
        "f64ComparisonUnresolved",
        format!("{reason} at {time:.17e} s ({parts})"),
    )
}

fn right_limit(
    matrix: &mut Matrix,
    devices: &mut [Device],
    time: f64,
    step: f64,
    preferred: &[usize],
) -> Result<Vec<f64>, Error> {
    let choices: Vec<_> = passive(devices).map(|(i, _)| i).collect();
    let mut trial = devices.to_vec();
    for &i in preferred {
        trial[i].conducting ^= true;
    }
    let seed: Vec<_> = choices.iter().map(|&i| trial[i].conducting).collect();
    // Try the incoming mode (or its bracketed changes), then nearby labels.
    // Only enumerate bounded switch sets in this comparison kernel.
    let width = choices.len();
    let masks = if width <= 12 { 1_usize << width } else { 1 };
    let sample = Sample::step(time, time);
    let mut closest = (f64::INFINITY, String::new());
    for distance in 0..=width.min(12) {
        for mask in (0..masks).filter(|m| m.count_ones() as usize == distance) {
            for (bit, &i) in choices.iter().enumerate() {
                trial[i].conducting =
                    seed[bit] ^ (mask.checked_shr(bit as u32).unwrap_or(0) & 1 != 0);
            }
            let Some(x) = matrix.solve(&trial, sample, step) else {
                continue;
            };
            // At a localized event, one representable time increment can
            // move a fast mode's margin by more than the nodal solve error.
            // This proposal band is independent of the audit on raw values.
            let envelope = if preferred.is_empty() {
                band(x)
            } else {
                16. * band(x)
            };
            let worst =
                passive(&trial).min_by(|&(_, a), &(_, b)| margin(a, x).total_cmp(&margin(b, x)));
            if let Some((_, d)) = worst {
                let deficit = -margin(d, x) / envelope;
                if deficit < closest.0 {
                    closest = (
                        deficit,
                        format!("{} {} {:.8e}", d.id, d.conducting, margin(d, x)),
                    );
                }
                if deficit > 1. {
                    continue;
                }
            }
            let tied = passive(&trial).any(|(_, d)| margin(d, x) <= envelope);
            let x = x.to_vec();
            if tied {
                save_storage(&mut trial, &x, 0.);
                let h = step * 1e-3;
                let sample = Sample::step(time + h, time);
                let bounds = probe_bounds(&trial, x.len(), sample);
                if !bounds.is_some_and(|bounds| {
                    passive(&trial).all(|(i, d)| {
                        let sign = Bound::raw(switch_sign(d).unwrap());
                        let margin = if d.conducting {
                            sign * bounds[d.branch()]
                        } else {
                            -sign * Bound::voltage(d, &bounds)
                        };
                        // A proposed change needs a definite outgoing sign.
                        // An unrelated tied label can retain its incoming mode
                        // if the probe does not resolve a violation.
                        margin.finite()
                            && if preferred.contains(&i) || d.conducting != devices[i].conducting {
                                margin.lo > 0.
                            } else {
                                margin.hi >= 0.
                            }
                    })
                }) {
                    continue;
                }
            }
            for &i in &choices {
                devices[i].conducting = trial[i].conducting;
            }
            return Ok(x);
        }
    }
    Err(failure(
        time,
        &format!(
            "No admissible f64 right limit, closest signed margin {} ({} bands)",
            closest.1, closest.0
        ),
        devices,
    ))
}

fn first_natural(
    matrix: &mut Matrix,
    devices: &[Device],
    start: f64,
    end: f64,
    step: f64,
) -> Result<(f64, Vec<usize>), Error> {
    let solve = |matrix: &mut Matrix, time| -> Result<Vec<f64>, Error> {
        matrix
            .solve(devices, Sample::step(time, start), step)
            .map(|x| x.to_vec())
            .ok_or_else(|| failure(time, "Singular f64 positive step", devices))
    };
    let mut witnesses = Vec::new();
    for d in devices {
        if let Kind::Sine(_, frequency) = d.kind
            && frequency > 0.
        {
            let phase = 2. * frequency * start;
            let first = (phase - 0.5).floor() + 1.5;
            let last = 2. * frequency * end;
            if last - first >= 16. {
                return Err(failure(
                    start,
                    "Too many source extrema in one comparison step",
                    devices,
                ));
            }
            for i in 0..=(last - first).max(0.) as usize {
                let at = (first + i as f64) / (2. * frequency);
                if at > start && at < end {
                    witnesses.push(at);
                }
            }
        }
    }
    witnesses.sort_by(f64::total_cmp);
    witnesses.dedup();
    let mut before = start;
    let mut bracket = None;
    // Sine extrema are additional witnesses, not a proof of the sign over
    // the remaining intervals. Unobserved coupled or multi-tone extrema
    // and a sign reversal followed by recovery can still be missed.
    for at in witnesses.into_iter().chain([end]) {
        let x = solve(matrix, at)?;
        let envelope = band(&x);
        if passive(devices).any(|(_, d)| margin(d, &x) < -envelope) {
            bracket = Some((at, x, envelope));
            break;
        }
        before = at;
    }
    let Some((at, x, envelope)) = bracket else {
        return Ok((end, Vec::new()));
    };
    let mut roots = Vec::new();
    for (i, d) in passive(devices).filter(|&(_, d)| margin(d, &x) < -envelope) {
        let (mut lo, mut hi) = (before, at);
        while lo.next_up() < hi {
            let mid = lo.midpoint(hi);
            let x = solve(matrix, mid)?;
            if margin(d, &x) < 0. {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        roots.push((lo, i));
    }
    let first = roots.iter().map(|&(t, _)| t).fold(end, f64::min);
    if first == start {
        return Err(failure(
            start,
            "Natural root at the current f64 boundary",
            devices,
        ));
    }
    Ok((
        first,
        roots
            .into_iter()
            .filter(|&(t, _)| t - first <= ROOT_TIME_TOLERANCE)
            .map(|(_, i)| i)
            .collect(),
    ))
}

fn audit_sample(
    audit: &mut Option<audit::Collector>,
    matrix: &mut Matrix,
    devices: &mut [Device],
    sample: Sample,
    x: &[f64],
) {
    if let Some(a) = audit {
        matrix.stamp(devices, sample);
        let mut rows = audit::FloatRows::default();
        rows.snapshot(&matrix.a, &matrix.b);
        a.observe_comparison(devices, sample, &rows, x);
    }
    save_storage(devices, x, sample.h);
    if let Some(a) = audit {
        a.commit_sample(devices, x, sample);
        a.start_interval(devices, x);
    }
}

fn read_gate(
    control: &Control,
    devices: &[Device],
    matrix: &mut Matrix,
    clocks: &[Clock],
    output: usize,
    time: f64,
    end: f64,
    step: f64,
) -> Result<bool, Error> {
    control.right_comparator_level(output, time, end, clocks, |at| {
        let x = if control.has_electrical_sensors() {
            matrix
                .solve(devices, Sample::step(at, time), step)
                .ok_or_else(|| failure(at, "Singular f64 comparator probe", devices))?
        } else {
            &[]
        };
        control.probe_comparator(output, time, at, false, &mut read_for_devices(devices, x))
    })
}

fn comparator_edges(
    control: &Control,
    matrix: &mut Matrix,
    devices: &[Device],
    start: f64,
    end: f64,
    step: f64,
) -> Result<(f64, Vec<ComparatorEdge>), Error> {
    if control.comparator_outputs().is_empty() {
        return Ok((end, Vec::new()));
    }
    let mut trial = control.clone();
    let mut differences = vec![0.; control.comparator_outputs().len()];
    let mut evaluate = |at, output| {
        trial.reset_trial(control);
        let x = if control.has_electrical_sensors() {
            matrix
                .solve(devices, Sample::step(at, start), step)
                .ok_or_else(|| failure(at, "Singular f64 comparator trial", devices))?
        } else {
            &[]
        };
        trial.trial_differences(
            at,
            at - start,
            read_for_devices(devices, x),
            &mut differences,
        )?;
        Ok::<_, Error>(trial.raw_difference(output))
    };
    let mut earliest = end;
    let mut crossings = Vec::new();
    for &output in control.comparator_outputs() {
        if !control.drives_power(output) {
            continue;
        }
        let high = control.gate_high("comparator", output, start)?;
        let old_side = |d: f64| if high { d } else { -d };
        let subdivisions = if control.nonlinear_search(output) {
            4
        } else {
            1
        };
        let mut lo = start;
        let mut before = old_side(control.raw_difference(output)).max(0.);
        for i in 1..=subdivisions {
            let mut hi = if i == subdivisions {
                end
            } else {
                start + (end - start) * (i as f64 / subdivisions as f64)
            };
            let before_corner = hi - 4. * CLOCK_EPSILON * hi;
            if before_corner <= lo {
                continue;
            }
            let mut after = old_side(evaluate(before_corner, output)?);
            if after >= 0. {
                lo = hi;
                before = after;
                continue;
            }
            hi = before_corner;
            let mut mid = lo + (hi - lo) * (before / (before - after));
            while !same_clock_time(lo, hi) && (hi - lo > ROOT_TIME_TOLERANCE || lo == start) {
                if mid <= lo || mid >= hi {
                    mid = lo.midpoint(hi);
                }
                let value = old_side(evaluate(mid, output)?);
                if value >= 0. {
                    lo = mid;
                    before = value;
                } else {
                    hi = mid;
                    after = value;
                }
                mid = commutation::next_probe(lo, hi, before, after);
            }
            if same_clock_time(hi, start) {
                continue;
            }
            save_comparator_edge(
                &mut earliest,
                &mut crossings,
                hi,
                ComparatorEdge {
                    output,
                    high: !high,
                    difference: evaluate(hi, output)?,
                },
            );
            break;
        }
    }
    Ok((earliest, crossings))
}

pub fn simulate_f64(
    document: &Document,
    audit_enabled: bool,
) -> Result<(Waveform, Vec<Warning>, IntegrationStep, Option<Audit>), Error> {
    let connections = document.circuit().connections();
    let signal_probes = signal_probes(document, &connections);
    let mut control = Control::compile(document, &connections, &signal_probes)?;
    let (mut devices, size, mut clocks) =
        assemble(document, &connections, &signal_probes, control.as_ref())?;
    let settings = &document.circuit().simulation;
    let (integration, divisions) =
        IntegrationStep::from_control(settings.time_step_s, control.as_ref());
    let step = integration.applied_s;
    let stop = settings.stop_time_s;
    let grid = |tick: u64| {
        if tick % divisions == 0 {
            (tick / divisions) as f64 * settings.time_step_s
        } else {
            tick as f64 * step
        }
    };
    let stride = settings
        .output_step_s
        .map(|h| ((h / settings.time_step_s).round() as u64).saturating_mul(divisions));
    let physical: Vec<_> = clocks
        .iter()
        .map(|c| control.as_ref().unwrap().drives_power(c.output))
        .collect();
    let timed: Vec<_> = devices
        .iter()
        .filter_map(|d| match d.kind {
            Kind::TimedSwitch(s) => Some(s),
            _ => None,
        })
        .collect();
    let resistors: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| match d.kind {
            Kind::Resistance {
                input: Some(input), ..
            } => Some((i, input)),
            _ => None,
        })
        .collect();
    let probes: Vec<_> = devices
        .iter()
        .enumerate()
        .flat_map(|(i, d)| {
            [RecordQuantity::Voltage, RecordQuantity::Current]
                .into_iter()
                .filter(move |&q| d.record.enabled(q))
                .map(move |q| (i, q))
        })
        .collect();
    let mut wave = Waveform::new(
        probes
            .iter()
            .map(|&(i, quantity)| Channel {
                name: format!("{}_{}", devices[i].id, quantity.unit()),
                unit: quantity.unit().into(),
            })
            .chain(control.iter().flat_map(Control::channels)),
    );
    let warnings = source_paths(&devices, step);
    let mut audit = audit_enabled.then(|| audit::Collector::new(&devices, true, step));
    let mut matrix = Matrix::new(size, step);
    let sensor_count = sensor_device_count(&devices);
    if let Some(c) = &mut control {
        for clock in &clocks {
            c.set_pwm_output(clock.output, clock.is_high(0.));
        }
        c.prepare_initial(step.min(stop), &clocks)?;
        update_comparator_gates(&mut devices, c, 0.)?;
        for clock in clocks.iter_mut().filter(|clock| clock.sampled.is_some()) {
            if !c.initially_known(clock.output) {
                continue;
            }
            let duty = c.duty(clock.output);
            clock.latch_initial(duty);
            c.latch_pwm(clock.id, 0, clock.pulse.frequency, duty);
            c.set_pwm_output(clock.output, clock.is_high(0.));
        }
        update_resistances(&mut devices, &resistors, c, 0., true)?;
    }
    let outgoing = |time: f64, end: f64| Sample {
        interior: time.midpoint(end),
        ..Sample::step(time, time)
    };
    let boundary = |time: f64, grid: f64, clocks: &[Clock], control: Option<&Control>| {
        let edge = next_discontinuity(time, clocks, &physical, &timed, control);
        if same_clock_time(grid, edge) {
            grid
        } else {
            grid.min(edge)
        }
    };
    update_drives(
        &mut devices,
        &clocks,
        outgoing(0., boundary(0., step.min(stop), &clocks, control.as_ref())),
    );
    let initial = right_limit(&mut matrix, &mut devices, 0., step, &[])?;
    save_storage(&mut devices, &initial, 0.);
    if let Some(c) = &mut control {
        let read = read_for_devices(&devices[..sensor_count], &initial);
        let mut probe = |c: &Control, output, start| {
            read_gate(
                c,
                &devices,
                &mut matrix,
                &clocks,
                output,
                start,
                step.min(stop),
                step,
            )
        };
        for clock in clocks.iter().filter(|clock| clock.sampled.is_some()) {
            if c.initially_known(clock.output) {
                continue;
            }
            c.preserve_pwm_inputs(clock.id);
        }
        c.capture(0., false, &read)?;
        c.finish_initial(&clocks, &mut probe, read)?;
        for clock in clocks.iter_mut().filter(|clock| clock.sampled.is_some()) {
            let duty = c.duty(clock.output);
            clock.latch_initial(duty);
            c.latch_pwm(clock.id, 0, clock.pulse.frequency, duty);
        }
        for clock in &clocks {
            c.set_pwm_output(clock.output, clock.is_high(0.));
        }
        update_comparator_gates(&mut devices, c, 0.)?;
        update_resistances(&mut devices, &resistors, c, 0., false)?;
        c.capture_after_latch(0., false, read_for_devices(&devices, &initial))?;
    }
    update_drives(
        &mut devices,
        &clocks,
        outgoing(0., boundary(0., step.min(stop), &clocks, control.as_ref())),
    );
    let mut right = right_limit(&mut matrix, &mut devices, 0., step, &[])?;
    audit_sample(
        &mut audit,
        &mut matrix,
        &mut devices,
        Sample::step(0., 0.),
        &right,
    );
    push_row(&mut wave, &devices, &probes, control.as_ref(), 0., &right)?;

    let mut time = 0.;
    let mut tick = 1;
    while time < stop {
        let nominal = boundary(time, grid(tick).min(stop), &clocks, control.as_ref());
        if nominal <= time {
            return Err(failure(time, "Non-advancing comparison clock", &devices));
        }
        let (end, crossings) = if let Some(c) = &control {
            comparator_edges(c, &mut matrix, &devices, time, nominal, step)?
        } else {
            (nominal, Vec::new())
        };
        let (mut at, natural) = first_natural(&mut matrix, &devices, time, end, step)?;
        if natural.is_empty() && same_clock_time(at, stop) {
            at = stop;
        }
        let crossings = if same_clock_time(at, end) {
            crossings.as_slice()
        } else {
            &[]
        };
        let sample = Sample::step(at, time);
        let left = matrix
            .solve(&devices, sample, step)
            .ok_or_else(|| failure(at, "Singular f64 arrival", &devices))?
            .to_vec();
        audit_sample(&mut audit, &mut matrix, &mut devices, sample, &left);
        let on_grid = same_clock_time(at, grid(tick));
        let record = stride.is_none_or(|stride| on_grid && tick % stride == 0) || at == stop;
        if record {
            push_row(&mut wave, &devices, &probes, control.as_ref(), at, &left)?;
        }
        if on_grid {
            tick += 1;
        }
        let mut command = false;
        let mut changed = false;
        if let Some(c) = &mut control {
            let read = read_for_devices(&devices[..sensor_count], &left);
            for clock in clocks
                .iter()
                .filter(|clock| clock.sampled.is_some() && clock.cycle_starts_at(at))
            {
                c.preserve_pwm_inputs(clock.id);
            }
            changed |= c.capture(at, at == stop, &read)?;
            let mut probe = |c: &Control, output, start| {
                read_gate(
                    c,
                    &devices,
                    &mut matrix,
                    &clocks,
                    output,
                    start,
                    grid(tick),
                    step,
                )
            };
            changed |= c.run_step(
                &clocks,
                at,
                sample.h,
                at == stop,
                crossings,
                Some(&mut probe),
                read,
            )?;
            let mut latched = false;
            for (clock, &physical) in clocks.iter_mut().zip(&physical) {
                if clock.sampled.is_some() {
                    let (switched, cycle) = clock.advance(at, c.duty(clock.output));
                    command |= switched && physical;
                    if let Some(cycle) = cycle {
                        c.latch_pwm(clock.id, cycle, clock.pulse.frequency, c.duty(clock.output));
                        latched = true;
                    }
                }
            }
            command |= update_comparator_gates(&mut devices, c, at)?;
            if latched {
                changed |=
                    c.capture_after_latch(at, at == stop, read_for_devices(&devices, &left))?;
            }
            command |= update_resistances(&mut devices, &resistors, c, at, false)?;
        }
        let next = boundary(at, grid(tick), &clocks, control.as_ref());
        command |= timed.iter().any(|s| same_clock_time(at, s.at))
            || clocks
                .iter()
                .zip(&physical)
                .any(|(c, &p)| p && c.fixed_switches(sample.interior, at.midpoint(next)));
        if command || !natural.is_empty() {
            let natural_event = !natural.is_empty();
            let modes: Vec<_> = devices.iter().map(|d| d.conducting).collect();
            update_drives(&mut devices, &clocks, outgoing(at, next));
            let roots: Vec<_> = natural
                .into_iter()
                .filter(|&i| switch_sign(&devices[i]).is_some())
                .collect();
            right = right_limit(&mut matrix, &mut devices, at, step, &roots)?;
            if natural_event && let Some(a) = &mut audit {
                a.split(
                    !on_grid,
                    devices
                        .iter()
                        .zip(modes)
                        .filter(|(d, incoming)| d.conducting != *incoming)
                        .count(),
                );
            }
            audit_sample(
                &mut audit,
                &mut matrix,
                &mut devices,
                Sample::step(at, at),
                &right,
            );
            if record {
                push_row(&mut wave, &devices, &probes, control.as_ref(), at, &right)?;
            }
        } else if record && changed {
            push_row(&mut wave, &devices, &probes, control.as_ref(), at, &left)?;
        }
        time = at;
    }
    Ok((
        wave,
        warnings,
        integration,
        audit.map(audit::Collector::finish),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc_trapezoid_uses_initial_right_derivative() {
        let doc = Document::from_bytes(br#"{
            "version": 7, "layout": {},
            "parts": {
                "G": {"type": "ground", "parameters": {}},
                "V": {"type": "dc", "parameters": {"voltage_V": 1}},
                "R": {"type": "resistor", "parameters": {"resistance_ohm": 1}},
                "C": {"type": "capacitor", "parameters": {"capacitance_F": 1, "initialVoltage_V": 0, "esr_ohm": 0}, "record": {"voltage": true}}
            },
            "nets": {
                "g": ["G.ref", "V.n", "C.n"],
                "source": ["V.p", "R.p"],
                "out": ["R.n", "C.p"]
            },
            "simulation": {"timeStep_s": 0.2, "stopTime_s": 0.4}
        }"#).unwrap();
        let (wave, _, _, audit) = simulate_f64(&doc, true).unwrap();
        let rows = wave.rows().collect::<Vec<_>>();
        assert_eq!(rows.len(), 3);
        for (tick, row) in rows.iter().enumerate() {
            let expected = 1. - (9_f64 / 11.).powi(tick as i32);
            assert!((row[1] - expected).abs() <= 1e-14);
        }
        let audit = audit.unwrap();
        assert_eq!(audit.linear_residual.unmeasured_rows, 0);
        assert!(audit.linear_residual.maximum.unwrap().eta <= 1e-12);
        assert_eq!(audit.max_capacitor_voltage_jump.unwrap().value, 0.);
    }
}
