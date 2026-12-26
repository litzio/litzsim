//! Stateless estimates for one series compensator in a measured loop.
//! The caller matches the sweep's simulationRevision to the original Document
//! and supplies that same document and its measured rows for every preview.
pub(super) mod feedback;
mod goal;
mod grid;
pub use grid::map_grid;
mod request;
pub use goal::Goal;
pub(in crate::circuit) use goal::pi_targets;
pub use request::{Preview, SavedTarget, request, request_from_rows, request_with_target};

use super::{Channel, Point, Response, response};
use crate::circuit::PartKind;
pub use crate::circuit::facts::Target;
use crate::circuit::facts::{
    AnalysisView, Network,
    reach::{Graph, Links, first_signals, reaches},
};
use crate::circuit::transfer::stored_numbers;
use crate::circuit::{Circuit, Document, Error, Part, SampleTiming};
use crate::solver::{SweepControl, sweep_control};
use crate::waves::{FrequencyRatio, Fundamental};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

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
        match part.kind() {
            PartKind::Pi => Ok(Self::Pi {
                kp: p["kp"].as_f64().unwrap(),
                ki: p["ki"].as_f64().unwrap(),
                period_s,
            }),
            PartKind::TransferFunction => Ok(Self::Transfer {
                numerator: stored_numbers(id, "numerator", &p["numerator"])?,
                denominator: stored_numbers(id, "denominator", &p["denominator"])?,
            }),
            PartKind::Gain => Ok(Self::Gain(p["gain"].as_f64().unwrap())),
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
    pub(super) feedback: Option<feedback::Site>,
    pub eligible: Vec<Candidate>,
    pub excluded: BTreeMap<String, &'static str>,
    /// Loop-wide advice. With `sampledRipple`, ripple can shift the predicted
    /// phase margin by several degrees. Measure again after applying the edit.
    pub advisory: Option<&'static str>,
}

enum LoopSampling {
    NoHold,
    Sampled,
    InjectionAfterSampler,
}

struct Paths<'a> {
    circuit: &'a Circuit,
    links: &'a Links<'a>,
    pi_feedback: Option<Graph<'a>>,
    periods: BTreeMap<&'a str, f64>,
    sampling: LoopSampling,
    advisory: Option<&'static str>,
}

fn clock_matches(a: f64, b: f64) -> bool {
    crate::solver::same_clock_time(a, b)
}

pub(in crate::circuit) fn is_compensator(kind: PartKind) -> bool {
    matches!(
        kind,
        PartKind::Pi | PartKind::Gain | PartKind::TransferFunction
    )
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
            .filter(|&id| circuit.parts[id].kind() != PartKind::Constant);
        let (Some(input), None) = (inputs.next(), inputs.next()) else {
            return false;
        };
        node = input;
    }
    true
}

fn dependencies<'a>(
    network: &'a Network<'a>,
    sweep: &SweepControl<'a>,
    injection: &str,
) -> Result<Paths<'a>, Error> {
    let circuit = network.numeric.circuit();
    let Links {
        edges,
        upstream,
        downstream,
    } = &network.links;
    let periods = sweep.periods()?;
    let mut sampling = LoopSampling::NoHold;
    let mut samples_injection = false;
    for &id in periods.keys() {
        // Command latches constrain the PI rate but do not hold a loop signal.
        if crate::circuit::timing::latches_command(&circuit.parts[id])
            || !reaches(edges, injection, id, None)
            || !reaches(edges, id, injection, None)
        {
            continue;
        }
        // A held output prevents prediction when it reaches INJ over
        // signal wires, without passing through the power stage.
        if reaches(downstream, id, injection, None) {
            sampling = LoopSampling::InjectionAfterSampler;
            samples_injection = false;
            break;
        }
        sampling = LoopSampling::Sampled;
        samples_injection |= reaches(downstream, injection, id, None);
    }
    // Only inspect sensors feeding INJ over signal wires, not a closed inner loop.
    let (advisory, pi_feedback) = if samples_injection {
        // Use the same resolved nodes as the solver, including common ground.
        // A separate series element breaks the match; polarity does not matter.
        let terminals = |id: &str| {
            let [p, n] = network.nodes.terminals(&network.nets, id)?;
            Some((p.min(n), p.max(n)))
        };
        let capacitors: BTreeSet<_> = circuit
            .parts
            .iter()
            .filter(|(_, part)| part.kind() == PartKind::Capacitor)
            .filter_map(|(id, _)| terminals(id))
            .collect();
        let sensors = first_signals(upstream, injection, |id| {
            circuit.parts[id].kind().is_sensor()
        });
        let advice = sensors
            .iter()
            .copied()
            .any(|id| {
                let across_capacitor = circuit.parts[id].kind() == PartKind::VoltageSensor
                    && terminals(id).is_some_and(|pair| capacitors.contains(&pair));
                !across_capacitor && reaches(edges, injection, id, None)
            })
            .then_some("sampledRipple");

        // The measured current includes the duty-dependent ripple. Its center
        // sample tracks the cycle mean to first order. For a sampled PI, don't
        // count this SOC as a second return around the injection. Keep the
        // timing edge for bypass checks and all other signal paths.
        let mut pi_feedback = None;
        for sampler in first_signals(downstream, injection, |id| periods.contains_key(id)) {
            if let Some(SampleTiming::OnCenter { pwm } | SampleTiming::OffCenter { pwm }) =
                circuit.parts[sampler].sample_timing(sampler)?
                && circuit.parts[&pwm].kind() == PartKind::DutyPwm
                && single_injected_path(circuit, upstream, injection, sampler)
                && sensors.iter().any(|sensor| {
                    circuit.parts[*sensor].kind() == PartKind::CurrentSensor
                        && reaches(edges, &pwm, sensor, Some(sampler))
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
        links: &network.links,
        pi_feedback,
        periods,
        sampling,
        advisory,
    })
}

// Either input may combine several carriers before reaching the comparator.
fn comparator_period(paths: &Paths<'_>, id: &str) -> Option<f64> {
    let parts = &paths.circuit.parts;
    first_signals(&paths.links.upstream, id, |node| {
        parts[node].kind() == PartKind::Carrier
    })
    .into_iter()
    .map(|node| crate::circuit::timing::fixed_period(&parts[node]))
    .reduce(f64::max)
}

// A block must dominate the return to the injection, and cannot remain
// in a cycle when the injection is cut.
fn exclusion(paths: &Paths<'_>, injection: &str, id: &str, part: &Part) -> Option<&'static str> {
    let graph = &paths.links.edges;
    let feedback = if part.kind() == PartKind::Pi && paths.periods.contains_key(id) {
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
        match (part.kind(), paths.periods.get(id)) {
            (PartKind::TransferFunction | PartKind::Pi, None)
                if matches!(paths.sampling, LoopSampling::Sampled) =>
            {
                Some("sampledLoop")
            }
            (PartKind::Pi, Some(&h)) => {
                let clocked = |node: &str| paths.periods.contains_key(node);
                let slower = |period| period > h && !clock_matches(period, h);
                if first_signals(&paths.links.upstream, id, clocked)
                    .into_iter()
                    .any(|node| {
                        slower(paths.periods[node]) && reaches(graph, injection, node, None)
                    })
                {
                    return Some("fastPi");
                }
                let outputs = first_signals(&paths.links.downstream, id, |node| {
                    clocked(node) || paths.circuit.parts[node].kind() == PartKind::Comparator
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
    network: &Network<'_>,
    sweep: &SweepControl<'_>,
    injection: &str,
    pi: &str,
) -> Result<Option<&'static str>, Error> {
    let paths = dependencies(network, sweep, injection)?;
    Ok(exclusion(&paths, injection, pi, &paths.circuit.parts[pi]))
}

pub(in crate::circuit) fn tunable_parameter(key: &str) -> bool {
    use crate::circuit::variables::{COEFFICIENT_KEYS, EXPRESSION};
    matches!(key, "kp" | "ki" | "gain" | EXPRESSION) || COEFFICIENT_KEYS.contains(&key)
}

/// Find series compensators for a loop-gain sweep at the given injection.
pub fn candidates(measured: &Document, injection: &str) -> Result<Candidates, Error> {
    Ok(Analysis::new(measured, injection)?.list)
}

/// Measurements stay fixed across the grid and every goal in a tuning map.
pub struct Analysis<'a> {
    view: AnalysisView<'a>,
    injection: Option<&'a str>,
    reference_hz: f64,
    list: Candidates,
}

impl<'a> Analysis<'a> {
    pub fn new(source: &'a Document, injection: &'a str) -> Result<Self, Error> {
        let view = AnalysisView::new(source)?;
        let (list, reference_hz) = candidates_for(&Network::new(&view)?, injection)?;
        Ok(Self {
            view,
            injection: Some(injection),
            reference_hz,
            list,
        })
    }
}

pub(in crate::circuit) fn candidates_for(
    network: &Network<'_>,
    injection: &str,
) -> Result<(Candidates, f64), Error> {
    let numeric = network.numeric;
    let sweep = sweep_control(numeric, Some(&network.nets), injection)?;
    let paths = dependencies(network, &sweep, injection)?;
    let mut result = Candidates {
        advisory: paths.advisory,
        feedback: feedback::Site::find(&paths, injection),
        ..Candidates::default()
    };
    for (id, part) in &numeric.0.parts {
        if !is_compensator(part.kind()) {
            continue;
        }
        if let Some(reason) = exclusion(&paths, injection, id, part) {
            result.excluded.insert(id.clone(), reason);
            continue;
        }
        let block = Compensator::read(id, part, paths.periods.get(id.as_str()).copied())?;
        let (targets, source) = network
            .origins
            .targets(id, part, tunable_parameter, false)?;
        let adjacent = |graph: &Graph<'_>| {
            graph
                .get(id.as_str())
                .into_iter()
                .flatten()
                .copied()
                .filter(|&node| {
                    node == injection
                        || (reaches(&paths.links.edges, injection, node, None)
                            && reaches(&paths.links.edges, node, injection, None))
                })
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        result.eligible.push(Candidate {
            before: adjacent(&paths.links.upstream),
            after: adjacent(&paths.links.downstream),
            id: id.clone(),
            block,
            targets,
            source,
        });
    }
    Ok((result, sweep.reference_hz))
}

pub struct Prediction {
    /// One entry per original row, with an error code for each gap.
    pub points: Vec<Result<Point, &'static str>>,
    pub response: Response,
    /// Same loop advice as [Candidates::advisory], independent of point warnings.
    pub advisory: Option<&'static str>,
}

fn estimate(
    old: &Compensator,
    new: &Compensator,
    mut p: Point,
    feedback: Option<(&feedback::Site, &serde_json::Value)>,
    goal: Option<Goal>,
) -> Result<Point, &'static str> {
    let before = old.at(p.hz).ok_or("nonFinite")?;
    let after = new.at(p.hz).ok_or("nonFinite")?;
    let ratio = FrequencyRatio::new(before, after);
    let measured = p.gain_db;
    p.gain_db += ratio.gain_db.ok_or(ratio.status)?;
    // solve imposes |C_new| = |C_old| * 10^(-measured/20) at a clean
    // sample. Preserve that identity through the magnitude -> dB round trip.
    // Never infer it from proximity to zero in a measurement or manual edit.
    if goal.is_some_and(|g| g.hz == p.hz) && !p.warned {
        let scale = measured.abs()
            + 20.
                * (1.
                    + before.re.hypot(before.im).log10().abs()
                    + after.re.hypot(after.im).log10().abs());
        // Budget 16 rounding steps for scaling, PI projection/reconstruction
        // and log conversion. Keep larger residuals (e.g. underflow) visible.
        if p.gain_db.abs() <= 16. * f64::EPSILON * scale {
            p.gain_db = 0.;
        }
    }
    p.phase_deg += ratio.phase_deg.ok_or(ratio.status)?;
    if let Some((site, row)) = feedback {
        site.correct(row, &mut p, &ratio)?;
    }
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
    let old = AnalysisView::new(measured)?;
    let new = draft.flatten()?;
    // Ignore drawing-only parameters and terminal ordering just like simulationRevision.
    let a = old.numeric().simulation_inputs();
    let original = a.require_part(id)?;
    let network = Network::new(&old)?;
    let sweep = sweep_control(network.numeric, Some(&network.nets), injection)?;
    let paths = dependencies(&network, &sweep, injection)?;
    let before = Compensator::read(id, original, paths.periods.get(id).copied())?;
    if let Some(reason) = exclusion(&paths, injection, id, original) {
        let mut error = Error::invalid(id, reason);
        error.reason = Some(reason);
        return Err(error);
    }
    predict_change(
        &a,
        &before,
        paths.advisory,
        new.numeric(),
        Some(injection),
        id,
        (points, None, None),
    )
}

fn predict_change(
    a: &Circuit,
    before: &Compensator,
    advisory: Option<&'static str>,
    draft: &Document,
    injection: Option<&str>,
    id: &str,
    (points, feedback, goal): (
        impl IntoIterator<Item = Option<Point>>,
        Option<(&feedback::Site, &[serde_json::Value])>,
        Option<Goal>,
    ),
) -> Result<Prediction, Error> {
    let b = draft.simulation_inputs();
    let part = check_change(a, &b, id)?;
    let period = if let Some(injection) = injection {
        sweep_control(draft, None, injection)?
            .periods()?
            .get(id)
            .copied()
    } else {
        // The target cut exists only in the sweep copy. check_change above
        // rules out changes to the clock or to any other block.
        match before {
            Compensator::Pi { period_s, .. } => *period_s,
            _ => None,
        }
    };
    let after = Compensator::read(id, part, period)?;
    let points: Vec<_> = points
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            estimate(
                before,
                &after,
                p.ok_or("missingMeasurement")?,
                feedback.map(|(site, rows)| (site, &rows[i])),
                goal,
            )
        })
        .collect();
    let response = response(points.iter().map(|p| p.as_ref().ok().copied()), true);
    Ok(Prediction {
        points,
        response,
        advisory,
    })
}

// Candidates from both revisions have already passed the loop and clock checks.
fn check_change<'a>(a: &Circuit, b: &'a Circuit, id: &str) -> Result<&'a Part, Error> {
    let original = a.require_part(id)?;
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
    Ok(part)
}
