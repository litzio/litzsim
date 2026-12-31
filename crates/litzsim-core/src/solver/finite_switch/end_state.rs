//! Stored quantities at the last accepted right limit, independent of the recorder.
use super::*;
use crate::circuit::{self, EditResult, Operation};
use serde_json::json;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndState {
    #[serde(rename = "time_s")]
    pub time_s: f64,
    events_processed: bool,
    on_grid: bool,
    storage: Vec<Stored>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    part_path: String,
    kind: String,
    unit: String,
    direction: String,
    value: f64,
}

impl Variable {
    fn fields(self) -> (PartKind, &'static str, &'static str, &'static str) {
        match self {
            Self::Current => (PartKind::Inductor, "initialCurrent_A", "A", "p->n"),
            Self::Voltage => (PartKind::Capacitor, "initialVoltage_V", "V", "p-n"),
        }
    }
}

/// Only a complete, unbranched transient has an end state. In particular, a
/// canceled solve can return a limit report but never returns these values.
pub fn simulate_with_end_state(
    document: &Document,
    limits: &mut Option<LimitReport>,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(ResultWave, EndState), Error> {
    let flat = document.flatten()?;
    let (state, wave) = transient(flat.numeric(), None, None, limits, should_stop)?;
    let storage = state
        .electrical
        .devices
        .iter()
        .filter_map(|device| {
            let stored = device.storage()?;
            let (kind, _, unit, direction) = stored.variable.fields();
            Some(Stored {
                part_path: device.id.into(),
                kind: kind.as_str().into(),
                unit: unit.into(),
                direction: direction.into(),
                value: stored.state,
            })
        })
        .collect();
    let end = EndState {
        time_s: state.events.time,
        events_processed: true,
        on_grid: state.events.on_grid,
        storage,
    };
    Ok((finish((state, wave)), end))
}

fn refuse(reason: &'static str, id: &str, message: impl Into<String>) -> Error {
    let mut error = Error::new("endStateUnavailable", message).with_reason(reason);
    error.target_id = Some(id.into());
    error
}

fn check_warnings(warnings: &[Warning]) -> Result<(), Error> {
    for warning in warnings {
        let reason = match warning.code.as_str() {
            "sourceStorageConflict" => "sourceStorageConflict",
            "firstSampleConflict" => "firstSampleConflict",
            "temporaryDrive" => "temporaryDrive",
            _ => continue,
        };
        let mut error = refuse(
            reason,
            warning
                .part_ids
                .first()
                .map_or("simulation", String::as_str),
            &warning.message,
        );
        error.related_ids.clone_from(&warning.part_ids);
        return Err(error);
    }
    Ok(())
}

fn check_parts(document: &Document, time: f64) -> Result<(), Error> {
    use PartKind::*;
    let parts = &document.circuit().parts;
    // Check the source before expanding. An instance path is never a
    // writable initial condition on its shared definition.
    let mut unsupported = Vec::new();
    for (id, part) in parts {
        if part.state.is_some() {
            continue;
        }
        let priority = match part.kind() {
            Ground | Label | Voltmeter | Ammeter | VoltageProbe | Dc | DcCurrent | Resistor
            | Inductor | Capacitor | Diode | Nmos | Pwm => continue,
            Subcircuit => 0,
            DigitalPwm | PhaseShiftPwm => 1,
            Pi | Integrator | TransferFunction => 2,
            Sampler => 3,
            _ => 4,
        };
        unsupported.push((priority, id, part.kind().as_str()));
    }
    if let Some(&(_, id, kind)) = unsupported.iter().min() {
        let detail = match parts[id].kind() {
            Subcircuit => "instance values cannot be written to a shared definition",
            DigitalPwm => "the PWM counter and pending updates cannot be restored",
            PhaseShiftPwm => "the switching clock and scheduled edges cannot be restored",
            Pi | Integrator => "the integral state cannot be restored",
            TransferFunction => "the filter state cannot be restored",
            Sampler => "the held sample and sample clock cannot be restored",
            Sine => "the phase of this time-dependent source is not transferred",
            IdealTransformer => "winding constraints are outside the supported connections",
            _ => "this part is outside the supported DC and fixed PWM circuits",
        };
        let mut error = refuse("unsupportedPart", id, format!("{id} ({kind}): {detail}"));
        error.related_ids = unsupported.iter().map(|(_, id, _)| (*id).clone()).collect();
        error.actual = Some(json!(
            unsupported
                .iter()
                .map(|(_, id, kind)| (id, kind))
                .collect::<BTreeMap<_, _>>()
        ));
        return Err(error);
    }
    for (id, part) in &document.numeric().circuit().parts {
        if part.state.is_none() && part.kind() == Pwm {
            let frequency = part.parameters["frequency_Hz"]
                .as_f64()
                .expect("numeric PWM");
            let cycle = (time * frequency).round();
            if cycle < 1. || !same_clock_time(time, cycle / frequency) {
                return Err(refuse(
                    "pwmPhase",
                    id,
                    format!("{id} is not at a period start at {time} s"),
                ));
            }
        }
    }
    Ok(())
}

impl EndState {
    /// Check the whole set before editing the working document. A drawing
    /// edit may keep the same simulation revision but requires a fresh REV.
    pub fn apply(
        &self,
        document: &Document,
        expected_revision: &str,
        simulation_revision: &str,
        warnings: &[Warning],
    ) -> Result<EditResult, Error> {
        let current = document.simulation_revision();
        if current != simulation_revision {
            let mut error = Error::new(
                "simulationRevisionConflict",
                "The simulation inputs changed after this run",
            );
            error.expected = Some(simulation_revision.into());
            error.actual = Some(current.into());
            return Err(error);
        }
        if !self.events_processed || self.time_s != document.stop_time_s() {
            return Err(refuse(
                "incompleteBoundary",
                "stopTime_s",
                "Expected the final processed boundary",
            ));
        }
        check_warnings(warnings)?;
        check_parts(document, self.time_s)?;

        let mut values = BTreeMap::new();
        for entry in &self.storage {
            if !entry.value.is_finite() || values.insert(entry.part_path.as_str(), entry).is_some()
            {
                return Err(refuse(
                    "invalidStorage",
                    &entry.part_path,
                    "Invalid or repeated storage value",
                ));
            }
        }
        let mut ops = Vec::new();
        for (id, part) in &document.circuit().parts {
            if part.state.is_some() {
                continue;
            }
            let variable = match part.kind() {
                PartKind::Inductor => Variable::Current,
                PartKind::Capacitor => Variable::Voltage,
                _ => continue,
            };
            let (kind, key, unit, direction) = variable.fields();
            if !part.parameters[key].is_number() {
                return Err(refuse(
                    "initialExpression",
                    id,
                    format!("{id}.{key} is an expression"),
                ));
            }
            let Some(entry) = values.remove(id.as_str()) else {
                return Err(refuse("missingStorage", id, "Missing end state"));
            };
            if entry.kind != kind.as_str() || entry.unit != unit || entry.direction != direction {
                return Err(refuse(
                    "invalidStorage",
                    id,
                    "Storage kind, unit or direction does not match",
                ));
            }
            ops.push(Operation::SetParameter {
                id: id.clone(),
                key: key.into(),
                value: entry.value.into(),
            });
        }
        if let Some((id, _)) = values.first_key_value() {
            return Err(refuse("invalidStorage", id, "Unexpected storage value"));
        }
        if ops.is_empty() {
            return Err(refuse(
                "noStorage",
                "parts",
                "No active inductor or capacitor",
            ));
        }

        let edit = circuit::apply(document, expected_revision, &ops)?;
        let flat = edit.document.flatten()?;
        let state = initial(flat.numeric(), None)?;
        let step = state.integration.applied_s;
        if !self.on_grid || !same_clock_time(self.time_s, (self.time_s / step).round() * step) {
            return Err(refuse(
                "offGrid",
                "stopTime_s",
                "End time is off the applied integration grid",
            ));
        }
        check_independent(&state.electrical)?;
        check_first_solution(state).map_err(|mut error| {
            // A singular matrix can have no single culprit. Report the
            // proposed storage set without blaming an arbitrary component.
            if error.target_id.is_none() && error.related_ids.is_empty() {
                error.related_ids = self.storage.iter().map(|s| s.part_path.clone()).collect();
            }
            error
        })?;
        if edit.receipt.before_revision == edit.receipt.after_revision {
            return Err(refuse(
                "noChanges",
                "parts",
                "All initial values already match the end state",
            ));
        }
        Ok(edit)
    }
}

// Run the same zero-time preparation, control update and right-limit solve
// as advance, without allocating a recorder for the entire run.
fn check_first_solution(mut state: State<'_>) -> Result<(), Error> {
    let step = state.integration.applied_s;
    let grid = state.events.next_grid(&state.integration, state.divisions);
    let electrical = &mut state.electrical;
    let mut updates = ControlRun::new(
        state.controls,
        None,
        &electrical.devices,
        state.document,
        step,
    );
    let mut solver = Integration::new(electrical, &mut updates, 0., step)?;
    solver.update_control(electrical, &state.events, grid, &mut updates)?;
    solver.right_limit(
        electrical,
        &state.events,
        grid,
        state.document.stop_time_s(),
        &updates,
        None,
    )?;
    check_warnings(&electrical.startup_warnings)?;
    check_warnings(electrical.source_warning.as_slice())
}

// Test the assembled ports so that labels, all grounds, bypasses and
// ammeters cannot disguise a shared voltage or current constraint.
fn check_independent(electrical: &Electrical) -> Result<(), Error> {
    let ground = electrical.x.len();
    let mut voltage: Vec<_> = (0..=ground).collect();
    let mut current = voltage.clone();
    let roots = |set: &mut [usize], d: &Device| {
        [d.p, d.n].map(|node| component_root(set, node.unwrap_or(ground)))
    };
    for d in &electrical.devices {
        if matches!(d.kind, Kind::Ammeter | Kind::Dc(_) if d.series_resistance == 0.)
            || matches!(d.kind, Kind::Nmos(_) | Kind::Diode(_))
        {
            let [p, n] = roots(&mut voltage, d);
            voltage[p] = n;
        }
        if !matches!(d.kind, Kind::Voltmeter | Kind::DcCurrent(_))
            && !d.storage().is_some_and(|s| s.variable == Variable::Current)
        {
            let [p, n] = roots(&mut current, d);
            current[p] = n;
        }
    }
    for d in &electrical.devices {
        let Some(storage) = d.storage() else { continue };
        match storage.variable {
            Variable::Voltage => {
                let [p, n] = roots(&mut voltage, d);
                if p == n {
                    return Err(refuse(
                        "capacitorLoop",
                        d.id,
                        format!(
                            "{} is in a loop with switches, ideal sources or other capacitors",
                            d.id
                        ),
                    ));
                }
                voltage[p] = n;
            }
            Variable::Current => {
                let [p, n] = roots(&mut current, d);
                if p != n {
                    return Err(refuse(
                        "inductorCutset",
                        d.id,
                        format!("{} does not have an independent current", d.id),
                    ));
                }
            }
        }
    }
    Ok(())
}
