//! Convert circuit connections and parts into solver devices and clocks.

use super::control::{Control, GateSource};
use super::{
    Clock, Device, Drive, Gate, Kind, Node, check_probe_reference, checked_series_resistance,
    component_root, device_kind,
};
use crate::circuit::{
    BODY_DIODE_FORWARD_VOLTAGE, Connections, Document, Error, PartKind, PinKind, Record,
    RecordQuantity, TRANSFORMER_PINS, TURNS_RATIO,
};
use std::collections::BTreeMap;

pub(super) struct Assembly<'a> {
    pub devices: Vec<Device<'a>>,
    pub size: usize,
    pub clocks: Vec<Clock<'a>>,
    pub gauges: Vec<usize>,
}

pub(super) fn assemble<'a>(
    document: &'a Document,
    connections: &Connections<'a>,
    signal_probes: &BTreeMap<&str, &str>,
    control: Option<&Control<'a>>,
) -> Result<Assembly<'a>, Error> {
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
        let mut error = Error::invalid(first, format!("Unconnected pins: {}", missing.join(", ")));
        error.reason = Some("unconnectedTerminal");
        error.related_ids = missing;
        return Err(error);
    }
    let pin_net = |id, pin| {
        connections
            .net_of(&format!("{id}.{pin}"))
            .expect("connected terminal")
    };
    let electrical = connections.electrical_nodes(circuit);
    let mut modeled_parts = circuit
        .parts
        .iter()
        .filter(|(_, part)| part.kind() != PartKind::Label)
        .peekable();
    let signal_only = modeled_parts.peek().is_some()
        && modeled_parts.all(|(id, part)| {
            let definition = part.kind().definition();
            signal_probes.contains_key(id.as_str())
                || definition.is_control() && definition.measurement.is_none()
        });
    if !electrical.has_ground() && !signal_only {
        let mut error = Error::invalid("ground", "Missing reference ground");
        error.reason = Some("missingReferenceGround");
        return Err(error);
    }

    let mut size = 0;
    let nodes: BTreeMap<_, _> = connections
        .nets
        .iter()
        .filter(|(_, net)| !net.terminals.is_empty() && !net.flow.is_signal())
        .map(|(&net, _)| {
            (
                net,
                electrical
                    .of_resolved_net(net)
                    .map(|_| take_index(&mut size)),
            )
        })
        .collect();
    let node_count = size;
    let pin_node = |id, pin| nodes[pin_net(id, pin)];
    let mut devices = Vec::new();
    let mut reference_probes = Vec::new();
    let mut clocks = Vec::new();
    let mut clock_indices = BTreeMap::new();
    for (id, part) in &circuit.parts {
        use PartKind::*;
        match part.kind() {
            Pwm | DutyPwm | DigitalPwm => {
                let output = control.expect("PWM is a control block").output_index(id);
                clock_indices.insert(id.as_str(), clocks.len());
                clocks.push(Clock::from_part(id, part, output)?);
            }
            DcCurrent | Dc | Sine | SignalVoltage | SignalCurrent | Resistor | VariableResistor
            | Inductor | Capacitor | IdealTransformer | Ground | Diode | Nmos | TimedSwitch
            | PhaseShiftPwm | Carrier | Comparator | Voltmeter | Ammeter | VoltageProbe | Label
            | VoltageSensor | CurrentSensor | Constant | Step | Ramp | Multiply | Atan2 | Sum
            | AbcToAlphaBeta | AlphaBetaToAbc | AlphaBetaToDq | DqToAlphaBeta | Sampler | Gain
            | Limiter | Integrator | Pi | MathFunction | TransferFunction | LowPassFilter
            | NotchFilter | PrController | Type2 | LeadLag | AcInjection | Not | And | Or | Xor
            | Sin | Cos | Port | InputPort | OutputPort | Subcircuit => {}
        }
    }
    for (id, part) in &circuit.parts {
        if matches!(
            part.kind(),
            PartKind::Ground | PartKind::Label | PartKind::IdealTransformer
        ) || signal_probes.contains_key(id.as_str())
        {
            continue;
        }
        let definition = part.kind().definition();
        if definition.is_control() && definition.measurement.is_none() {
            continue;
        }
        let series_resistance = checked_series_resistance(id, part)?;
        let kind = match part.kind() {
            PartKind::Nmos => {
                let (source, inverted) = control.expect("NMOS has a control output").gate(id);
                let gate = match source {
                    GateSource::Pwm(id) => Gate::Clock(clock_indices[id]),
                    GateSource::Digital { pwm, b } => Gate::Digital {
                        clock: clock_indices[pwm],
                        b,
                    },
                    GateSource::Signal { output } | GateSource::PhaseShift { output, .. } => {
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
                    body: part.parameters[BODY_DIODE_FORWARD_VOLTAGE]
                        .as_f64()
                        .filter(|&vf| vf > 0.0)
                        .map(|_| take_index(&mut size)),
                })
            }
            PartKind::VariableResistor => Kind::Resistance {
                // Sensor-dependent commands start open for the initial sensor read.
                ohms: f64::INFINITY,
                input: Some(
                    control
                        .expect("resistor has a control output")
                        .power_input(id),
                ),
            },
            PartKind::SignalVoltage | PartKind::SignalCurrent => Kind::SignalSource {
                input: control
                    .expect("source has a control output")
                    .power_input(id),
                gain: part.parameters["gain"].as_f64().expect("validated gain"),
                voltage: part.kind() == PartKind::SignalVoltage,
                ramp: Default::default(),
            },
            _ => device_kind(id, part)?,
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
        let branch = (!matches!(
            kind,
            Kind::DcCurrent(_) | Kind::Resistance { .. } | Kind::Voltmeter
        ))
        .then(|| take_index(&mut size));
        let always_recorded = definition.always_recorded();
        let record = Record {
            voltage: part.record.voltage || always_recorded == Some(RecordQuantity::Voltage),
            current: part.record.current || always_recorded == Some(RecordQuantity::Current),
            ..Default::default()
        };
        let p = pin_node(id.as_str(), p);
        if n.is_none()
            && let Some(node) = p
        {
            reference_probes.push((id, node));
        }
        let n = n.and_then(|pin| pin_node(id.as_str(), pin));
        let device = Device {
            id,
            kind,
            p,
            n,
            branch,
            record,
            series_resistance,
            driven: false,
            conducting: false,
        };
        let body = device.body_diode();
        devices.push(device);
        // The body diode with a forward voltage is an ordinary diode from
        // source to drain, next to the channel it shares the ID with. The
        // channel device reports the current of both.
        if body.is_some() {
            let vf = part.parameters[BODY_DIODE_FORWARD_VOLTAGE]
                .as_f64()
                .expect("validated parameter");
            devices.push(Device {
                id,
                kind: Kind::Diode(vf),
                p: n,
                n: p,
                branch: body,
                record: Record::default(),
                series_resistance,
                driven: false,
                conducting: false,
            });
        }
    }
    // Preserve branch order and keep two-ports after the single-port devices.
    for (id, part) in &circuit.parts {
        if part.kind() != PartKind::IdealTransformer {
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
            record: Record::default(),
            series_resistance: 0.0,
            driven: false,
            conducting: false,
        });
    }
    let mut components = node_components(&devices, node_count);
    let ground = component_root(&mut components, node_count);
    for (id, node) in reference_probes {
        let reference = component_root(&mut components, node);
        if reference != ground {
            let island = nodes
                .iter()
                .filter_map(|(&net, index)| {
                    index
                        .filter(|&i| component_root(&mut components, i) == reference)
                        .map(|_| net)
                })
                .collect::<Vec<_>>();
            let mut error = Error::invalid(
                id,
                format!(
                    "Voltage probe {id} has no reference ground in floating island (nets: {})",
                    island.join(", ")
                ),
            );
            error.reason = Some("floatingReference");
            error.related_ids = island.into_iter().map(str::to_owned).collect();
            return Err(error);
        }
    }
    let gauges = (0..node_count)
        .filter(|&i| i != ground && component_root(&mut components, i) == i)
        .collect();
    Ok(Assembly {
        devices,
        size,
        clocks,
        gauges,
    })
}

// An ideal transformer couples differential voltages without joining the
// common-mode references of its windings. Voltage measurements add no path.
pub(super) fn node_components<'a, 'd: 'a>(
    devices: impl IntoIterator<Item = &'a Device<'d>>,
    nodes: usize,
) -> Vec<usize> {
    let mut parent = (0..=nodes).collect::<Vec<_>>();
    let mut join = |p: Node, n: Node| {
        let i = component_root(&mut parent, p.unwrap_or(nodes));
        let j = component_root(&mut parent, n.unwrap_or(nodes));
        parent[i.max(j)] = i.min(j);
    };
    for device in devices
        .into_iter()
        .filter(|d| !matches!(d.kind, Kind::Voltmeter))
    {
        join(device.p, device.n);
        if let Some((p, n, _)) = device.transformer() {
            join(p, n);
        }
    }
    parent
}

fn take_index(size: &mut usize) -> usize {
    let index = *size;
    *size += 1;
    index
}
