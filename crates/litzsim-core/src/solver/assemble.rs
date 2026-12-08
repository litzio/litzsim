//! Convert circuit connections and parts into solver devices and clocks.

use super::control::{Control, GateSource};
use super::{
    Clock, Device, Drive, Gate, Kind, check_probe_reference, checked_series_resistance, device_kind,
};
use crate::circuit::{
    Connections, DIGITAL_PWM_KIND, Document, Error, PinKind, Record, RecordQuantity,
    SIGNAL_CURRENT_KIND, SIGNAL_VOLTAGE_KIND, TRANSFORMER_KIND, TRANSFORMER_PINS, TURNS_RATIO,
    part_definition,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn assemble<'a>(
    document: &'a Document,
    connections: &Connections<'a>,
    signal_probes: &BTreeMap<&str, &str>,
    control: Option<&Control<'a>>,
) -> Result<(Vec<Device<'a>>, usize, Vec<Clock<'a>>), Error> {
    check_probe_reference(document, signal_probes)?;
    let circuit = document.circuit();
    let mut missing: Vec<_> = circuit
        .parts
        .iter()
        .flat_map(|(id, part)| {
            part.pins().into_iter().filter_map(move |(pin, _, kind)| {
                if kind.is_signal() || kind == PinKind::NetLabel {
                    return None;
                }
                let terminal = format!("{id}.{pin}");
                connections.net_of(&terminal).is_none().then_some(terminal)
            })
        })
        .collect();
    missing.sort_unstable();
    if let Some(first) = missing.first() {
        return Err(Error::invalid(
            first,
            format!("Unconnected pins: {}", missing.join(", ")),
        ));
    }
    let pin_net = |id, pin| {
        connections
            .net_of(&format!("{id}.{pin}"))
            .expect("connected terminal")
    };
    let grounds: BTreeSet<_> = circuit
        .parts
        .iter()
        .filter(|(_, part)| part.kind == "ground")
        .map(|(id, _)| pin_net(id.as_str(), "ref"))
        .collect();
    let mut modeled_parts = circuit
        .parts
        .iter()
        .filter(|(_, part)| part.kind != "label")
        .peekable();
    let signal_only = modeled_parts.peek().is_some()
        && modeled_parts.all(|(id, part)| {
            let definition = part_definition(&part.kind).expect("validated part");
            signal_probes.contains_key(id.as_str())
                || definition.is_control() && definition.measurement.is_none()
        });
    if grounds.is_empty() && !signal_only {
        return Err(Error::invalid("ground", "Missing reference ground"));
    }

    let mut size = 0;
    let nodes: BTreeMap<_, _> = connections
        .nets
        .iter()
        .filter(|(_, net)| !net.terminals.is_empty() && !net.signal)
        .map(|(&net, _)| (net, (!grounds.contains(net)).then(|| take_index(&mut size))))
        .collect();
    let pin_node = |id, pin| nodes[pin_net(id, pin)];
    let mut devices = Vec::new();
    let mut clocks = Vec::new();
    let mut clock_indices = BTreeMap::new();
    for (id, part) in &circuit.parts {
        if matches!(part.kind.as_str(), "pwm" | "dutyPwm" | DIGITAL_PWM_KIND) {
            let output = control.expect("PWM is a control block").output_index(id);
            clock_indices.insert(id.as_str(), clocks.len());
            clocks.push(Clock::from_part(id, part, output)?);
        }
    }
    for (id, part) in &circuit.parts {
        if matches!(part.kind.as_str(), "ground" | "label" | TRANSFORMER_KIND)
            || signal_probes.contains_key(id.as_str())
        {
            continue;
        }
        let definition = part_definition(&part.kind).expect("validated part");
        let is_control = definition.is_control();
        if is_control && definition.measurement.is_none() {
            continue;
        }
        let series_resistance = checked_series_resistance(id, part)?;
        let kind = if part.kind == "nmos" {
            let (source, inverted) = control.expect("NMOS has a control output").gate(id);
            let gate = match source {
                GateSource::Pwm(id) => Gate::Clock(clock_indices[id]),
                GateSource::Digital { pwm, b } => Gate::Digital {
                    clock: clock_indices[pwm],
                    b,
                },
                GateSource::Comparator { output } | GateSource::PhaseShift { output, .. } => {
                    Gate::Comparator {
                        output,
                        high: false,
                    }
                }
            };
            Kind::Nmos(Drive {
                gate,
                inverted,
                held: false,
            })
        } else if part.kind == "variableResistor" {
            Kind::Resistance {
                // Sensor-dependent commands start open for the initial sensor read.
                ohms: f64::INFINITY,
                input: Some(
                    control
                        .expect("resistor has a control output")
                        .power_input(id),
                ),
            }
        } else if matches!(
            part.kind.as_str(),
            SIGNAL_VOLTAGE_KIND | SIGNAL_CURRENT_KIND
        ) {
            Kind::SignalSource {
                input: control
                    .expect("source has a control output")
                    .power_input(id),
                gain: part.parameters["gain"].as_f64().expect("validated gain"),
                voltage: part.kind == SIGNAL_VOLTAGE_KIND,
            }
        } else {
            device_kind(id, part)?
        };
        let (p, n) = match definition.measurement {
            Some(probe) => (probe.from_pin, probe.to_pin),
            None => {
                let [p, n] = definition
                    .recording_pins
                    .unwrap_or_else(|| [definition.pins[0], definition.pins[1]]);
                (p, Some(n))
            }
        };
        let branch = (!matches!(kind, Kind::Resistance { .. } | Kind::Voltmeter))
            .then(|| take_index(&mut size));
        let always_recorded = definition.always_recorded();
        let record = Record {
            voltage: part.record.voltage || always_recorded == Some(RecordQuantity::Voltage),
            current: part.record.current || always_recorded == Some(RecordQuantity::Current),
            ..Default::default()
        };
        devices.push(Device {
            winding_history: None,
            id,
            kind,
            p: pin_node(id.as_str(), p),
            n: n.and_then(|pin| pin_node(id.as_str(), pin)),
            branch,
            record,
            series_resistance,
            driven: false,
            conducting: false,
        });
    }
    // Preserve branch order and keep two-ports after the single-port devices.
    for (id, part) in &circuit.parts {
        if part.kind != TRANSFORMER_KIND {
            continue;
        }
        let [p, n, p2, n2] = TRANSFORMER_PINS.map(|pin| pin_node(id.as_str(), pin));
        let ratio = part.parameters[TURNS_RATIO]
            .as_f64()
            .expect("validated ratio");
        for (pin, a, b) in [("p1/n1", p, n), ("p2/n2", p2, n2)] {
            if let Some(source) = devices.iter().find(|d| {
                matches!(
                    d.kind,
                    Kind::Dc(_) | Kind::Sine(..) | Kind::SignalSource { voltage: true, .. }
                ) && d.series_resistance == 0.0
                    && ((d.p, d.n) == (a, b) || (d.p, d.n) == (b, a))
            }) {
                return Err(Error::invalid(
                    id,
                    format!(
                        "{} {pin}: ideal voltage source {} is directly in parallel",
                        id, source.id
                    ),
                ));
            }
        }
        let branch = size;
        size += 2;
        devices.push(Device {
            id,
            kind: Kind::IdealTransformer { p2, n2, ratio },
            p,
            n,
            branch: Some(branch),
            winding_history: None,
            record: Record::default(),
            series_resistance: 0.0,
            driven: false,
            conducting: false,
        });
    }
    Ok((devices, size, clocks))
}

fn take_index(size: &mut usize) -> usize {
    let index = *size;
    *size += 1;
    index
}
