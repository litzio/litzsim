use super::*;

pub(super) struct Input<'a, 'd> {
    pub e: &'a Electrical<'d>,
    pub control: Option<&'a Control<'d>>,
    pub start: f64,
    pub method: IntegrationMethod,
}

struct Sampled<'d> {
    devices: Vec<Device<'d>>,
    x: Vec<f64>,
}

impl Path {
    fn note(&mut self, input: &Input, t: f64, x: &[f64]) -> bool {
        let mut violated = false;
        for (i, good, bad) in &mut self.brackets {
            let m = margin(&input.e.devices[*i], x).unwrap();
            if m < MARGIN_FLOOR {
                violated = true;
                if bad.is_none_or(|(at, _)| t < at) {
                    *bad = Some((t, m));
                }
            } else if good.is_none_or(|(at, _)| t > at) && bad.is_none_or(|(at, _)| t < at) {
                *good = Some((t, m));
            }
        }
        violated
    }
}

impl Probe {
    // Re-evaluate every prefix from the original history. An intermediate
    // stage is a hint, never an endpoint on either comparison curve.
    fn sample<'d>(
        &mut self,
        input: &Input<'_, 'd>,
        end: f64,
        split: bool,
        check_inside: bool,
    ) -> Result<Result<Sampled<'d>, f64>, ()> {
        let mut devices = input.e.devices.clone();
        let mid = input.start.midpoint(end);
        let mut from = input.start;
        for to in split.then_some(mid).into_iter().chain([end]) {
            if to <= from {
                return Err(());
            }
            self.rows
                .solve(
                    &devices,
                    Sample::step(to, from),
                    input.method,
                    input.control,
                )
                .map_err(|_| ())?;
            if check_inside {
                let invalid = |x: &[f64]| devices.iter().any(|d| invalid_margin(d, x));
                if let Some(t) = self.rows.stage_end
                    && t > from
                    && t < to
                    && invalid(&self.rows.stage_x)
                {
                    return Ok(Err(t));
                }
                if to < end && invalid(&self.rows.x) {
                    return Ok(Err(to));
                }
            }
            self.rows.commit(&mut devices);
            from = to;
        }
        Ok(Ok(Sampled {
            devices,
            x: self.rows.x.clone(),
        }))
    }

    // Test only the proposed turn-off(s), with all storage held. A singular
    // instantaneous system cannot certify the signs of the other junctions.
    fn cut(
        &mut self,
        input: &Input,
        t: f64,
        point: &Sampled,
        off: usize,
    ) -> Option<Vec<(usize, bool)>> {
        let mut devices = point.devices.clone();
        devices[off].conducting = false;
        self.rows
            .solve_instant(&devices, Sample::step(t, input.start), 0., input.control)
            .ok()?;
        Some(
            devices
                .iter()
                .enumerate()
                .filter_map(|(i, d)| {
                    if i == off {
                        return None;
                    }
                    margin(d, &self.rows.x).map(|m| (i, m < 0.))
                })
                .collect(),
        )
    }

    fn search<'d>(
        &mut self,
        input: &Input<'_, 'd>,
        limit: f64,
        split: bool,
        proposed: Option<usize>,
    ) -> Result<(Path, Sampled<'d>), ()> {
        let e = input.e;
        let mut path = Path {
            valid: input.start,
            brackets: e
                .devices
                .iter()
                .enumerate()
                .filter_map(|(i, d)| passive_junction(d).map(|_| (i, None, None)))
                .collect(),
            ..Path::default()
        };
        let mut good = Sampled {
            devices: e.devices.clone(),
            x: e.x.clone(),
        };
        if path.note(input, input.start, &e.x) {
            path.unresolved = true;
            return Ok((path, good));
        }
        let mut end = self.extrema.next(input.start, limit);
        let mut bad = None;
        let mut hint = false;
        loop {
            if end <= path.valid || (split && input.start.next_up() >= end) {
                path.unresolved |= bad.is_none();
                break;
            }
            let point = match self.sample(input, end, split, true)? {
                Ok(point) => point,
                Err(t) => {
                    if t <= path.valid {
                        path.unresolved = true;
                        break;
                    }
                    end = t;
                    hint = true;
                    continue;
                }
            };
            if path.note(input, end, &point.x) {
                path.violated = Some(end);
                bad = Some(point);
            } else {
                path.valid = end;
                good = point;
                if hint {
                    // The earlier stage ceased to violate on re-solve.
                    path.unresolved = true;
                    break;
                }
            }
            hint = false;
            if let Some(hi) = path.violated {
                end = path.valid.midpoint(hi);
                if end >= hi || end <= path.valid {
                    break;
                }
            } else if end == limit {
                break;
            } else {
                end = self.extrema.next(end, limit);
            }
        }
        // An earlier violation can displace a later valid sample on
        // a non-monotone margin. Keep the common valid side in that case.
        for (i, lo, hi) in &mut path.brackets {
            if let (Some((l, _)), Some((h, _))) = (*lo, *hi)
                && l >= h
            {
                *lo = margin(&e.devices[*i], &good.x).map(|m| (path.valid, m));
            }
        }
        if let (Some(hi), Some(bad)) = (path.violated, bad) {
            path.first = path
                .brackets
                .iter()
                .filter_map(|&(i, _, _)| invalid_margin(&e.devices[i], &bad.x).then_some(i))
                .collect();
            // Compare the same single cut as the actual proposal. Do
            // not infer that every co-candidate switches at this time.
            let mut off = path
                .first
                .iter()
                .copied()
                .filter(|&i| e.devices[i].conducting);
            path.cut = proposed
                .filter(|&i| e.devices[i].conducting && path.first.contains(&i))
                .or_else(|| off.next());
            if let Some(i) = path.cut {
                path.after_off = self.cut(input, hi, &bad, i);
                path.unresolved |= path.after_off.is_none();
            }
        }
        Ok((path, good))
    }

    pub(super) fn compare(
        &mut self,
        input: &Input,
        limit: f64,
        natural: Option<(f64, usize)>,
    ) -> Result<Comparison, ()> {
        let (a, mut whole) = self.search(input, limit, false, natural.map(|x| x.1))?;
        let (b, mut halves) = self.search(input, limit, true, natural.map(|x| x.1))?;
        let through = a.valid.min(b.valid);
        let mut candidate_conflict = a.first != b.first || a.after_off != b.after_off;
        let time_delta = a.violated.zip(b.violated).map(|(x, y)| y - x);
        let mut trial_off = None;
        if let Some((at, i)) = natural {
            candidate_conflict |= !a.first.contains(&i) || !b.first.contains(&i);
            if input.e.devices[i].conducting {
                // Compare signs at the actual proposal too. A coarse root
                // can overshoot even when both refined paths agree.
                let point = self.sample(input, at, false, false)?.map_err(|_| ())?;
                trial_off = self.cut(input, at, &point, i);
                candidate_conflict |=
                    trial_off.is_none() || trial_off != a.after_off || trial_off != b.after_off;
            }
        }
        let mut result = Comparison {
            through,
            suspect: candidate_conflict || a.unresolved || b.unresolved,
            paths: [a, b],
            time_delta,
            trial_off,
            candidate_conflict,
            ..Comparison::default()
        };
        if through <= input.start.next_up() {
            result.suspect = true;
            return Ok(result);
        }
        // Never compare extrapolated endpoints beyond the earlier event.
        for (split, point) in [(false, &mut whole), (true, &mut halves)] {
            if result.paths[usize::from(split)].valid != through {
                match self.sample(input, through, split, true)? {
                    Ok(p) if !p.devices.iter().any(|d| invalid_margin(d, &p.x)) => *point = p,
                    _ => {
                        result.suspect = true;
                        return Ok(result);
                    }
                }
            }
        }
        for (i, d) in input.e.devices.iter().enumerate() {
            if let Some(s) = d.storage() {
                let delta =
                    |p: &Sampled| s.scale * (p.devices[i].storage().unwrap().state - s.state);
                let (x, y) = (delta(&whole), delta(&halves));
                // Reporting units only (1 pC or 1 pWb plus 0.1% of the
                // larger increment). No comparison to a cutoff.
                let normalized = (x - y).abs() / (1e-12 + 1e-3 * x.abs().max(y.abs()));
                result
                    .storage
                    .push((i, s.variable == Variable::Voltage, x, y, normalized));
                result.score = result.score.max(normalized);
            }
            if let Some(start) = margin(d, &input.e.x) {
                let ends = [&whole, &halves].map(|p| margin(d, &p.x).unwrap());
                let slopes = ends.map(|m| (m - start) / (through - input.start));
                result.suspect |= ends[0] * ends[1] < 0. || slopes[0] * slopes[1] < 0.;
                result.margins.push((i, ends, slopes));
            }
        }
        Ok(result)
    }
}
