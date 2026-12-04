//! Exact mode enumeration shared by startup, edges and natural events.
use super::{
    Device, Error, Kind, Sample, SearchOutcome, System, audit, commutation::Root,
    diagnose_constraint, rectifiers, right_limit, switch_sign, voltage_loop_error,
};

pub(super) fn select(
    devices: &mut [Device<'_>],
    system: &mut System,
    sample: Sample,
    rectifiers: &[rectifiers::Group],
    search: &mut audit::Search<'_>,
    try_current_mode: bool,
    failed_column: usize,
    event: Option<&Root>,
) -> Result<Vec<right_limit::Row>, Error> {
    use super::diagnostic_257 as diag;
    let dump = diag::MARGIN.get();
    let started = dump.then(std::time::Instant::now);
    let counts_before = dump.then(|| search.diagnostic_counts());
    let mut valid_labels = Vec::new();
    search.exact_start();
    let all: Vec<_> = devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| switch_sign(d).map(|_| i))
        .collect();
    // A rounded MNA solution is a candidate only. If its exact certificate
    // fails, search every group. If it succeeds, passivity fixes the storage
    // trajectory; a strictly signed right-hand diode must keep its mode.
    let prepared = system.prepared.take();
    let mut cached = try_current_mode.then(|| {
        let labels = all
            .iter()
            .map(|&i| devices[i].conducting)
            .collect::<Vec<_>>();
        // The planner may already hold this very certificate.
        let candidate = match prepared {
            Some(p)
                if event.is_none()
                    && p.sample == right_limit::Prepared::key(sample)
                    && p.labels == labels =>
            {
                p.candidate
            }
            _ => {
                search.exact_visit();
                right_limit::candidate_at(devices, system, sample, search.observes_rows(), event)
            }
        };
        (labels, candidate)
    });
    let switches = if let Some((
        _,
        right_limit::Candidate::Valid {
            derivatives,
            sharing,
            ..
        },
    )) = &cached
    {
        all.iter()
            .copied()
            .filter(|&i| {
                let device = &devices[i];
                // A positive representative can hide a feasible zero-current
                // branch. Its alternate mode must still be considered.
                right_limit::tied(device, derivatives)
                    || sharing.iter().any(|range| {
                        range.branch == device.branch()
                            && range.contains_zero(switch_sign(device).unwrap())
                    })
            })
            .collect::<Vec<_>>()
    } else {
        all.clone()
    };
    let initial_valid = matches!(&cached, Some((_, right_limit::Candidate::Valid { .. })));
    search.exact_width(
        switches.len(),
        matches!(&cached, Some((_, right_limit::Candidate::Valid { .. }))),
    );
    let mut states = vec![false; switches.len()];
    let mut found: Option<(
        Vec<f64>,
        Vec<bool>,
        Vec<right_limit::Row>,
        Option<audit::ExactRows>,
        Vec<right_limit::sharing::Range>,
    )> = None;
    let mut uncertified = None;
    let mut voltage_conflict = None;
    let mut sharing_difference = None;
    let mut union = vec![false; switches.len()];
    let mut internal = None;
    let mut unique_potential = true;
    loop {
        for (&index, &closed) in switches.iter().zip(&states) {
            devices[index].conducting = closed;
        }
        let same = cached.as_ref().is_some_and(|(labels, _)| {
            all.iter()
                .zip(labels)
                .all(|(&i, &on)| devices[i].conducting == on)
        });
        let mode = if same {
            search.reuse();
            cached.take().unwrap().1
        } else {
            search.exact_visit();
            right_limit::candidate_at(devices, system, sample, search.observes_rows(), event)
        };
        match mode {
            right_limit::Candidate::Valid {
                values,
                derivatives,
                rows,
                sharing,
                unique_potential: unique_mode_potential,
            } => {
                if dump {
                    valid_labels.push(diag::labels(devices));
                }
                unique_potential &= unique_mode_potential;
                if let Some((_, _, prior, _, _)) = &found {
                    if let Some((column, order, left, right)) =
                        right_limit::difference(prior, &derivatives)
                    {
                        let internal = internal.get_or_insert_with(|| {
                            rectifiers::current_columns(devices, derivatives[0].len()).1
                        });
                        let device =
                            devices
                                .iter()
                                .find(|d| d.branch == Some(column))
                                .or_else(|| {
                                    devices
                                        .iter()
                                        .find(|d| d.p == Some(column) || d.n == Some(column))
                                });
                        let id = device.map_or("circuit", |d| d.id);
                        let mut error = Error::new(
                            "nonUniqueCircuit",
                            format!(
                                "Distinct right-limit outputs at {} s: {id}, derivative order {order} can take either {left} or {right}",
                                sample.time
                            ),
                        );
                        error.target_id = Some(id.into());
                        if !right_limit::same_external(prior, &derivatives, internal) {
                            search.outcome(SearchOutcome::DistinctOutputs);
                            return Err(error);
                        }
                        sharing_difference.get_or_insert(error);
                    }
                }
                for (any, &on) in union.iter_mut().zip(&states) {
                    *any |= on;
                }
                // With identical voltages, any admissible current of a
                // smaller mode is feasible with all its tied rectifiers
                // closed. Only this superset can certify the global minimum.
                if found.as_ref().is_none_or(|(_, prior, _, _, old_sharing)| {
                    (!sharing.is_empty() || !old_sharing.is_empty())
                        && states.iter().filter(|&&on| on).count()
                            > prior.iter().filter(|&&on| on).count()
                }) {
                    found = Some((values, states.clone(), derivatives, rows, sharing));
                }
            }
            right_limit::Candidate::NonUnique {
                column,
                order,
                low,
                high,
            } => {
                let id = devices
                    .iter()
                    .find(|d| d.branch == Some(column))
                    .map_or("node", |d| d.id);
                let mut error = diagnose_constraint(devices, failed_column, sample);
                error.code = "nonUniqueCircuit".into();
                error.message.push_str(&format!(
                    " ({id}: derivative order {order} can take either {low} or {high})"
                ));
                search.outcome(SearchOutcome::NonUniqueMode);
                return Err(error);
            }
            right_limit::Candidate::Unbounded(column) => {
                search.outcome(SearchOutcome::UnboundedMode);
                return Err(diagnose_constraint(devices, column, sample));
            }
            right_limit::Candidate::Precision(equation) => uncertified = Some(equation),
            right_limit::Candidate::VoltageConflict(group) => {
                voltage_conflict.get_or_insert(group);
            }
            right_limit::Candidate::Rejected => {}
        }
        let Some(bit) = states.iter().position(|v| !*v) else {
            break;
        };
        states[..bit].fill(false);
        states[bit] = true;
    }
    if let Some(equation) = uncertified {
        return Err(Error::new(
            "insufficientPrecision",
            format!(
                "Unable to certify {equation} at {} s: {}",
                sample.time,
                devices.iter().map(|d| d.id).collect::<Vec<_>>().join(", ")
            ),
        ));
    }
    if let Some((values, states, derivatives, rows, sharing)) = found {
        if let Some(error) = sharing_difference
            && (sharing.is_empty() || union != states)
        {
            search.outcome(SearchOutcome::DistinctOutputs);
            return Err(error);
        }
        if !sharing.is_empty() && (!unique_potential || union != states) {
            search.outcome(SearchOutcome::NonUniqueMode);
            let mut error = diagnose_constraint(devices, failed_column, sample);
            error.code = "nonUniqueCircuit".into();
            return Err(error);
        }
        // Round the solved voltage difference once, before rounding either node.
        // Only the accepted initial/edge/positive solve commits these values.
        for (i, d) in devices.iter().enumerate() {
            if let Some(state) = d.exact_endpoint(&derivatives[0], sample.time)? {
                system.exact_endpoints.push((i, state));
            }
        }
        for (&index, closed) in switches.iter().zip(states) {
            devices[index].conducting = closed;
        }
        if let Some(started) = started {
            let seconds = started.elapsed().as_secs_f64();
            let (solves, reuses) = search.diagnostic_counts();
            let counts_before = counts_before.unwrap();
            let solves = solves - counts_before.0;
            let reuses = reuses - counts_before.1;
            let switches: Vec<_> = switches.iter().map(|&i| devices[i].id).collect();
            let ports: Vec<_> = devices
                .iter()
                .filter(|d| switch_sign(d).is_some())
                .map(|d| (d.id, d.p, d.n, d.branch(), switch_sign(d).unwrap() as i32))
                .collect();
            let exact_values: Vec<_> = derivatives[0].iter().map(ToString::to_string).collect();
            diag::row(serde_json::json!({"search":sample.time, "k":switches.len(),
                "switches":switches, "initial_valid":initial_valid,
                "zero_ties":diag::zero_ties(devices,&derivatives[0]), "exact_solves":solves,
                "reuses":reuses, "walk":solves + reuses - 1, "seconds":seconds,
                "valid_labels":valid_labels, "selected":diag::labels(devices),
                "ports":ports, "exact_values":exact_values,
                "sharing":sharing.len(), "unique_potential":unique_potential}));
        }
        system.rhs = values;
        system.exact = true;
        search.accept_sharing(devices, sample, &sharing, &system.rhs);
        system.sharing = sharing;
        search.accept_exact(devices, sample, rows, &system.rhs, &derivatives);
        if sample.h > 0.0 && super::cutsets::requires_coordinates(devices, system.rhs.len()) {
            system.winding_solution =
                Some(super::cutsets::Endpoint::Discrete(derivatives[0].clone()));
        }
        return Ok(derivatives);
    }
    if sample.h == 0.
        && let Some(error) =
            super::cutsets::incompatible_currents(devices, system.rhs.len(), sample.time, event)
    {
        return Err(error);
    }
    if let Some(mut group) = voltage_conflict {
        for rectifier in rectifiers {
            rectifier.include_members(&mut group, devices);
        }
        group.sort_unstable_by_key(|&i| (devices[i].branch != Some(failed_column), devices[i].id));
        group.dedup();
        let ids: Vec<_> = group.iter().map(|&i| devices[i].id).collect();
        let mut error = voltage_loop_error(devices, &ids, sample.time);
        if group.iter().any(|i| switches.contains(i)) {
            error.message.insert_str(
                0,
                "No diode mode satisfies the specified currents and voltages. ",
            );
        }
        return Err(error);
    }
    for &index in &switches {
        devices[index].conducting = false;
    }
    let mut error = diagnose_constraint(devices, failed_column, sample);
    if !switches.is_empty() && error.message.starts_with("Floating node") {
        let ids: Vec<_> = devices
            .iter()
            .filter(|d| !matches!(d.kind, Kind::Voltmeter))
            .map(|d| d.id)
            .collect();
        error.message = format!(
            "No diode mode satisfies the specified currents and voltages at {} s: {}",
            sample.time,
            ids.join(", ")
        );
    }
    Err(error)
}
