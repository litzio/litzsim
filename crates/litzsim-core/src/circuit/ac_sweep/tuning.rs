//! Stateless estimates for one series compensator in a measured loop.
//! The caller matches the sweep's simulationRevision to the original Document
//! and supplies that same document and its measured rows for every preview.
mod goal;
mod grid;
pub use grid::map_grid;
mod request;
pub(in crate::circuit) mod targets;
pub use goal::Goal;
pub(in crate::circuit) use goal::pi_targets;
pub use request::{Preview, request};

use super::{Point, Response, response};
use crate::circuit::connections::ElectricalNodes;
use crate::circuit::transfer::stored_numbers;
use crate::circuit::{
    Circuit, Connections, DIGITAL_PWM_KIND, Document, Error, PHASE_SHIFT_PWM_KIND, Part, PinKind,
    SampleTiming, TRANSFER_FUNCTION_KIND,
};
use crate::waves::{FrequencyRatio, Fundamental};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;
pub use targets::Target;

#[derive(Debug, serde::Serialize)]
#[serde(tag = "type", content = "values", rename_all = "camelCase")]
pub enum Compensator {
    Pi {
        kp: f64,
        ki: f64,
        period_s: Option<f64>,
    },
    #[serde(rename = "transferFunction")]
    Transfer {
        numerator: Vec<f64>,
        denominator: Vec<f64>,
    },
    Gain(f64),
}

impl Compensator {
    fn read(id: &str, part: &Part, period_s: Option<f64>) -> Result<Self, Error> {
        let p = &part.parameters;
        match part.kind.as_str() {
            "pi" => Ok(Self::Pi {
                kp: p["kp"].as_f64().unwrap(),
                ki: p["ki"].as_f64().unwrap(),
                period_s,
            }),
            TRANSFER_FUNCTION_KIND => Ok(Self::Transfer {
                numerator: stored_numbers(id, "numerator", &p["numerator"])?,
                denominator: stored_numbers(id, "denominator", &p["denominator"])?,
            }),
            "gain" => Ok(Self::Gain(p["gain"].as_f64().unwrap())),
            _ => Err(Error::invalid(id, "Unsupported compensator")),
        }
    }

    /// C(j 2π f), or None at a pole or outside finite arithmetic.
    pub fn at(&self, hz: f64) -> Option<Fundamental> {
        let w = TAU * hz;
        if !w.is_finite() || w <= 0. {
            return None;
        }
        let (re, im) = match self {
            Self::Gain(k) => (*k, 0.),
            Self::Pi {
                kp,
                ki,
                period_s: None,
            } => (*kp, -ki / w),
            Self::Pi {
                kp,
                ki,
                period_s: Some(h),
            } => {
                // The current error is integrated before output:
                // h/(1-exp(-jωh)) = h/2 (1 - j cot(ωh/2)).
                let half = ki * h / 2.;
                (kp + half, -half / (w * h / 2.).tan())
            }
            Self::Transfer {
                numerator,
                denominator,
            } => {
                // Descending powers, as evaluated by the circuit projection.
                let poly = |a: &[f64]| a.iter().fold((0., 0.), |(r, i), c| (c - w * i, w * r));
                let (a, b) = poly(numerator);
                let (c, d) = poly(denominator);
                let scale = c.hypot(d);
                let (x, y) = (c / scale, d / scale);
                ((a * x + b * y) / scale, (b * x - a * y) / scale)
            }
        };
        re.hypot(im).is_finite().then_some(Fundamental { re, im })
    }
}

#[derive(Debug)]
pub struct Candidate {
    /// Expanded ID, including the instance path.
    pub id: String,
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub block: Compensator,
    pub targets: Vec<Target>,
    pub source: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Default)]
pub struct Candidates {
    pub eligible: Vec<Candidate>,
    pub excluded: BTreeMap<String, &'static str>,
    /// Loop-wide advice. With `sampledRipple`, ripple can shift the predicted
    /// phase margin by several degrees. Measure again after applying the edit.
    pub advisory: Option<&'static str>,
}

pub(in crate::circuit) type Graph<'a> = BTreeMap<&'a str, Vec<&'a str>>;

enum LoopSampling {
    NoHold,
    Sampled,
    InjectionAfterSampler,
}

struct Paths<'a> {
    circuit: &'a Circuit,
    edges: Graph<'a>,
    pi_feedback: Option<Graph<'a>>,
    inputs: Graph<'a>,
    outputs: Graph<'a>,
    periods: BTreeMap<&'a str, f64>,
    sampling: LoopSampling,
    advisory: Option<&'static str>,
}

pub(in crate::circuit) struct Links<'a> {
    pub edges: Graph<'a>,
    pub upstream: Graph<'a>,
    pub downstream: Graph<'a>,
}

pub(in crate::circuit) fn links<'a>(
    circuit: &'a Circuit,
    connections: &Connections<'a>,
    nodes: &ElectricalNodes<'a>,
) -> Result<Links<'a>, Error> {
    let mut edges = Graph::new();
    let mut upstream = Graph::new();
    let mut downstream = Graph::new();
    for (&name, net) in &connections.nets {
        let mut driver = None;
        let mut inputs = Vec::new();
        // Treat a connected power stage as mutually dependent. A common
        // reference alone cannot transmit a perturbation between stages.
        let mut first = None;
        for &pin in &net.terminals {
            let id = pin.rsplit_once('.').unwrap().0;
            match circuit.require_pin(pin)? {
                PinKind::SignalOutput => driver = Some(id),
                PinKind::SignalInput => inputs.push(id),
                PinKind::Electrical if nodes.of_resolved_net(name).is_some() => {
                    if let Some(other) = first {
                        edges.entry(other).or_default().push(id);
                        edges.entry(id).or_default().push(other);
                    } else {
                        first = Some(id);
                    }
                }
                _ => {}
            }
        }
        if let Some(from) = driver {
            for to in inputs {
                edges.entry(from).or_default().push(to);
                upstream.entry(to).or_default().push(from);
                downstream.entry(from).or_default().push(to);
            }
        }
    }
    // A duty-dependent sampling instant is also a feedback path.
    for (id, part) in &circuit.parts {
        if let Some(SampleTiming::OnCenter { pwm } | SampleTiming::OffCenter { pwm }) =
            part.sample_timing(id)?
        {
            let (source, _) = circuit
                .parts
                .get_key_value(&pwm)
                .ok_or_else(|| Error::invalid(id, "Missing PWM"))?;
            edges.entry(source).or_default().push(id);
        }
    }
    Ok(Links {
        edges,
        upstream,
        downstream,
    })
}

// A second signal (e.g. a slope compensation ramp) can still vary with
// sample time after cutting INJ. Only explicit constants are time independent
// by construction. Stop at INJ so the measured side is left untouched.
fn single_injected_path(
    circuit: &Circuit,
    upstream: &Graph<'_>,
    injection: &str,
    sampler: &str,
) -> bool {
    let mut node = sampler;
    let mut visited = BTreeSet::new();
    while node != injection {
        if !visited.insert(node) {
            return false;
        }
        let mut inputs = upstream
            .get(node)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&id| circuit.parts[id].kind != "constant");
        let (Some(input), None) = (inputs.next(), inputs.next()) else {
            return false;
        };
        node = input;
    }
    true
}

fn dependencies<'a>(doc: &'a Document, injection: &str) -> Result<Paths<'a>, Error> {
    let circuit = doc.circuit();
    let connections = circuit.connections();
    let nodes = connections.electrical_nodes(circuit);
    let Links {
        edges,
        upstream,
        downstream,
    } = links(circuit, &connections, &nodes)?;
    let periods = crate::solver::sweep_sample_periods(doc, injection)?;
    let mut sampling = LoopSampling::NoHold;
    let mut samples_injection = false;
    for &id in periods.keys() {
        // Command latches constrain the PI rate but do not hold a loop signal.
        if matches!(
            circuit.parts[id].kind.as_str(),
            "dutyPwm" | DIGITAL_PWM_KIND | PHASE_SHIFT_PWM_KIND
        ) || !reaches(&edges, injection, id, None)
            || !reaches(&edges, id, injection, None)
        {
            continue;
        }
        // A held output prevents prediction when it reaches INJ over
        // signal wires, without passing through the power stage.
        if reaches(&downstream, id, injection, None) {
            sampling = LoopSampling::InjectionAfterSampler;
            samples_injection = false;
            break;
        }
        sampling = LoopSampling::Sampled;
        samples_injection |= reaches(&downstream, injection, id, None);
    }
    // Only inspect sensors feeding INJ over signal wires, not a closed inner loop.
    let (advisory, pi_feedback) = if samples_injection {
        // Use the same resolved nodes as the solver, including common ground.
        // A separate series element breaks the match; polarity does not matter.
        let terminals = |id: &str| {
            let [p, n] = nodes.terminals(&connections, id)?;
            Some((p.min(n), p.max(n)))
        };
        let capacitors: BTreeSet<_> = circuit
            .parts
            .iter()
            .filter(|(_, part)| part.kind == "capacitor")
            .filter_map(|(id, _)| terminals(id))
            .collect();
        let sensors = first_signals(&upstream, injection, |id| {
            matches!(
                circuit.parts[id].kind.as_str(),
                "currentSensor" | "voltageSensor"
            )
        });
        let advice = sensors
            .iter()
            .copied()
            .any(|id| {
                let across_capacitor = circuit.parts[id].kind == "voltageSensor"
                    && terminals(id).is_some_and(|pair| capacitors.contains(&pair));
                !across_capacitor && reaches(&edges, injection, id, None)
            })
            .then_some("sampledRipple");

        // The measured current includes the duty-dependent ripple. Its center
        // sample tracks the cycle mean to first order. For a sampled PI, don't
        // count this SOC as a second return around the injection. Keep the
        // timing edge for bypass checks and all other signal paths.
        let mut pi_feedback = None;
        for sampler in first_signals(&downstream, injection, |id| periods.contains_key(id)) {
            if let Some(SampleTiming::OnCenter { pwm } | SampleTiming::OffCenter { pwm }) =
                circuit.parts[sampler].sample_timing(sampler)?
                && circuit.parts[&pwm].kind == "dutyPwm"
                && single_injected_path(circuit, &upstream, injection, sampler)
                && sensors.iter().any(|sensor| {
                    circuit.parts[*sensor].kind == "currentSensor"
                        && reaches(&edges, &pwm, sensor, Some(sampler))
                })
            {
                let graph = pi_feedback.get_or_insert_with(|| edges.clone());
                graph
                    .get_mut(pwm.as_str())
                    .unwrap()
                    .retain(|&to| to != sampler);
            }
        }
        (advice, pi_feedback)
    } else {
        (None, None)
    };
    Ok(Paths {
        circuit,
        edges,
        pi_feedback,
        inputs: upstream,
        outputs: downstream,
        periods,
        sampling,
        advisory,
    })
}

/// Reachability after cutting one block. Start with the successors so a
/// return to the start requires at least one edge.
pub(in crate::circuit) fn reaches<'a>(
    graph: &Graph<'a>,
    start: &'a str,
    end: &str,
    cut: Option<&str>,
) -> bool {
    let mut pending = graph.get(start).cloned().unwrap_or_default();
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if Some(id) == cut || !visited.insert(id) {
            continue;
        }
        if id == end {
            return true;
        }
        if let Some(next) = graph.get(id) {
            pending.extend(next);
        }
    }
    false
}

// Follow signal wires only, stopping at the first match on each branch.
pub(in crate::circuit) fn first_signals<'a>(
    links: &Graph<'a>,
    id: &str,
    stop: impl Fn(&str) -> bool,
) -> Vec<&'a str> {
    let mut pending = links.get(id).cloned().unwrap_or_default();
    let mut visited = BTreeSet::new();
    let mut found = Vec::new();
    while let Some(node) = pending.pop() {
        if !visited.insert(node) {
            continue;
        }
        if stop(node) {
            found.push(node);
        } else if let Some(next) = links.get(node) {
            pending.extend(next);
        }
    }
    found
}

// Either input may combine several carriers before reaching the comparator.
fn comparator_period(paths: &Paths<'_>, id: &str) -> Option<f64> {
    let parts = &paths.circuit.parts;
    first_signals(&paths.inputs, id, |node| parts[node].kind == "carrier")
        .into_iter()
        .map(|node| 1. / parts[node].parameters["frequency_Hz"].as_f64().unwrap())
        .reduce(f64::max)
}

// A block must dominate the return to the injection, and cannot remain
// in a cycle when the injection is cut.
fn exclusion(paths: &Paths<'_>, injection: &str, id: &str, part: &Part) -> Option<&'static str> {
    let graph = &paths.edges;
    let feedback = if part.kind == "pi" && paths.periods.contains_key(id) {
        paths.pi_feedback.as_ref().unwrap_or(graph)
    } else {
        graph
    };
    if matches!(paths.sampling, LoopSampling::InjectionAfterSampler) {
        Some("injectionAfterSampler")
    } else if !reaches(graph, injection, id, None) || !reaches(graph, id, injection, None) {
        Some("outsideLoop")
    } else if reaches(graph, injection, injection, Some(id)) {
        Some("bypass")
    } else if reaches(feedback, id, id, Some(injection)) {
        Some("feedback")
    } else {
        match (part.kind.as_str(), paths.periods.get(id)) {
            (TRANSFER_FUNCTION_KIND | "pi", None)
                if matches!(paths.sampling, LoopSampling::Sampled) =>
            {
                Some("sampledLoop")
            }
            ("pi", Some(&h)) => {
                let clocked = |node: &str| paths.periods.contains_key(node);
                let slower = |period| period > h && !crate::solver::same_clock_time(period, h);
                if first_signals(&paths.inputs, id, clocked)
                    .into_iter()
                    .any(|node| {
                        slower(paths.periods[node]) && reaches(graph, injection, node, None)
                    })
                {
                    return Some("fastPi");
                }
                let outputs = first_signals(&paths.outputs, id, |node| {
                    clocked(node) || paths.circuit.parts[node].kind == "comparator"
                });
                for node in outputs {
                    if !reaches(graph, node, injection, None) {
                        continue;
                    }
                    let Some(period) = paths
                        .periods
                        .get(node)
                        .copied()
                        .or_else(|| comparator_period(paths, node))
                    else {
                        return Some("unknownCarrier");
                    };
                    if slower(period) {
                        return Some("fastPi");
                    }
                }
                None
            }
            _ => None,
        }
    }
}

/// Apply the same cut and duty-dependent sampling checks without requiring editable gains.
pub(in crate::circuit) fn series_pi(
    numeric: &Document,
    injection: &str,
    pi: &str,
) -> Result<Option<&'static str>, Error> {
    let paths = dependencies(numeric, injection)?;
    Ok(exclusion(&paths, injection, pi, &numeric.0.parts[pi]))
}

/// Find series compensators for a loop-gain sweep at the given injection.
pub fn candidates(measured: &Document, injection: &str) -> Result<Candidates, Error> {
    let flat = measured.flatten()?;
    let numeric = flat.numeric();
    let paths = dependencies(numeric, injection)?;
    let mut result = Candidates {
        advisory: paths.advisory,
        ..Candidates::default()
    };
    let instances = measured.instance_info();
    for (id, part) in &numeric.0.parts {
        if !matches!(part.kind.as_str(), "pi" | "gain" | TRANSFER_FUNCTION_KIND) {
            continue;
        }
        if let Some(reason) = exclusion(&paths, injection, id, part) {
            result.excluded.insert(id.clone(), reason);
            continue;
        }
        let block = Compensator::read(id, part, paths.periods.get(id.as_str()).copied())?;
        let (targets, source) = targets::collect(measured, &instances, id, part)?;
        let adjacent = |graph: &Graph<'_>| {
            graph
                .get(id.as_str())
                .into_iter()
                .flatten()
                .copied()
                .filter(|&node| {
                    node == injection
                        || (reaches(&paths.edges, injection, node, None)
                            && reaches(&paths.edges, node, injection, None))
                })
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        result.eligible.push(Candidate {
            before: adjacent(&paths.inputs),
            after: adjacent(&paths.outputs),
            id: id.clone(),
            block,
            targets,
            source,
        });
    }
    Ok(result)
}

pub struct Prediction {
    /// One entry per original row, with an error code for each gap.
    pub points: Vec<Result<Point, &'static str>>,
    pub response: Response,
    /// Same loop advice as [Candidates::advisory], independent of point warnings.
    pub advisory: Option<&'static str>,
}

fn estimate(old: &Compensator, new: &Compensator, mut p: Point) -> Result<Point, &'static str> {
    let before = old.at(p.hz).ok_or("nonFinite")?;
    let after = new.at(p.hz).ok_or("nonFinite")?;
    let ratio = FrequencyRatio::new(before, after);
    p.gain_db += ratio.gain_db.ok_or(ratio.status)?;
    p.phase_deg += ratio.phase_deg.ok_or(ratio.status)?;
    p.phase_deg -= 360. * ((p.phase_deg - 180.) / 360.).ceil();
    if p.gain_db.is_finite() && p.phase_deg.is_finite() {
        Ok(p)
    } else {
        Err("nonFinite")
    }
}

/// Apply T_measured × C_draft / C_measured to the original loop measurements.
/// The caller keeps the original warnings and failed row details by index.
/// On a shared edit, Error.related_ids lists the other affected instances.
pub fn predict(
    measured: &Document,
    draft: &Document,
    injection: &str,
    id: &str,
    points: impl IntoIterator<Item = Option<Point>>,
) -> Result<Prediction, Error> {
    let old = measured.flatten()?;
    let new = draft.flatten()?;
    // Ignore drawing-only parameters and terminal ordering just like simulationRevision.
    let a = old.numeric().simulation_inputs();
    let b = new.numeric().simulation_inputs();
    let original = a.require_part(id)?;
    let paths = dependencies(old.numeric(), injection)?;
    let before = Compensator::read(id, original, paths.periods.get(id).copied())?;
    if let Some(reason) = exclusion(&paths, injection, id, original) {
        let mut error = Error::invalid(id, reason);
        error.reason = Some(reason);
        return Err(error);
    }
    let changed: Vec<_> = a
        .parts
        .keys()
        .chain(b.parts.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|&key| {
            key != id
                && (a.parts.get(key).map(|p| (&p.kind, &p.parameters))
                    != b.parts.get(key).map(|p| (&p.kind, &p.parameters))
                    || a.math_programs.get(key) != b.math_programs.get(key))
        })
        .cloned()
        .collect();
    if !changed.is_empty() {
        let mut err = Error::invalid(id, "Other parts changed");
        err.related_ids = changed;
        return Err(err);
    }
    let part = b.require_part(id)?;
    if a.nets != b.nets
        || a.simulation != b.simulation
        || part.kind != original.kind
        || [
            "sampleClock",
            "initialIntegral",
            "initialState",
            "min",
            "max",
        ]
        .iter()
        .any(|&key| part.parameters.get(key) != original.parameters.get(key))
    {
        return Err(Error::invalid(
            id,
            "Loop, clock, limits or initial conditions changed",
        ));
    }
    let periods = crate::solver::sweep_sample_periods(new.numeric(), injection)?;
    let after = Compensator::read(id, part, periods.get(id).copied())?;
    let points: Vec<_> = points
        .into_iter()
        .map(|p| estimate(&before, &after, p.ok_or("missingMeasurement")?))
        .collect();
    let response = response(points.iter().map(|p| p.as_ref().ok().copied()), true);
    Ok(Prediction {
        points,
        response,
        advisory: paths.advisory,
    })
}
