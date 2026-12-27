//! Replay one candidate conflict. Only trial solves see the interior knots.
//! The original control interval and restart flags cover the entire prefix.
use super::*;
use std::sync::Arc;

struct Knot {
    at: f64,
    storage: Vec<(usize, Storage)>,
}

pub(in super::super) struct Prefix {
    origin: f64,
    knots: Vec<Knot>,
    selected: Vec<usize>,
    other: Vec<usize>,
    keep: Vec<usize>,
}

impl Prefix {
    fn new(origin: f64, rows: &Rows, blocks: &Blocks, retry: &interval_probe::Retry) -> Self {
        let mut active = vec![false; blocks.count];
        for &i in &retry.junctions {
            active[blocks.of_device[i]] = true;
        }
        let (selected, other) = rows
            .storage_devices
            .iter()
            .copied()
            .partition(|&i| active[blocks.of_device[i]]);
        let keep = blocks
            .of_variable
            .iter()
            .enumerate()
            .filter_map(|(i, b)| b.filter(|&b| !active[b]).map(|_| i))
            .collect();
        Self {
            origin,
            knots: Vec::new(),
            selected,
            other,
            keep,
        }
    }

    fn save(&mut self, at: f64, rows: &Rows, devices: &[Device]) {
        let mut reached = devices.to_vec();
        rows.commit(&mut reached);
        self.knots.push(Knot {
            at,
            storage: self
                .selected
                .iter()
                .map(|&i| (i, reached[i].storage().unwrap()))
                .collect(),
        });
    }

    fn solve(
        &self,
        rows: &mut Rows,
        devices: &[Device],
        at: f64,
        method: IntegrationMethod,
        control: Option<&Control>,
    ) -> Result<(), Error> {
        // Observation and root probes can go backwards. At a knot, reproduce
        // its incoming step rather than trying to advance by zero.
        let whole = Sample::step(at, self.origin);
        let Some(knot) = self.knots.iter().rev().find(|k| k.at < at) else {
            return rows.solve(devices, whole, method, control);
        };
        let mut local = devices.to_vec();
        for &(i, storage) in &knot.storage {
            local[i].kind = Kind::Storage(storage);
        }
        rows.solve(&local, Sample::step(at, knot.at), method, control)?;
        if self.other.is_empty() {
            return Ok(());
        }

        // Other blocks still advance once from the original left limit.
        // Evaluate their margins at the local stage time, too.
        let mut original = scratch(rows, devices);
        if let Some(t) = rows.stage_end.filter(|&t| t > self.origin) {
            original.solve(devices, Sample::step(t, self.origin), method, control)?;
            for &i in &self.keep {
                rows.stage_x[i] = original.x[i];
            }
        }
        original.solve(devices, whole, method, control)?;
        for &i in &self.other {
            rows.history[i] = original.history[i];
        }
        // An ideal voltage source can feed both blocks. Recover its current
        // with the two sets of final companions, then retain the exact
        // full-width variables for every unselected block.
        if self.selected.is_empty() {
            rows.x.copy_from_slice(&original.x);
        } else {
            for &i in &rows.storage_devices {
                let (state, width) = rows.history[i];
                rows.companions[i] = Some(Companion::euler(state, width));
            }
            rows.stage::<false>(devices, whole, true, false, false, control)
                .map_err(|error| error.report(devices))?;
        }
        for &i in &self.keep {
            rows.x[i] = original.x[i];
        }
        Ok(())
    }
}

fn scratch(rows: &Rows, devices: &[Device]) -> Rows {
    let mut fresh = Rows::new(rows.x.len(), rows.step, devices);
    fresh.gauges.clone_from(&rows.gauges);
    fresh
}

impl Rows {
    pub(in super::super) fn solve_prefix(
        &mut self,
        devices: &[Device],
        at: f64,
        method: IntegrationMethod,
        control: Option<&Control>,
    ) -> Result<(), Error> {
        let prefix = self.prefix.take().unwrap();
        let result = prefix.solve(self, devices, at, method, control);
        self.prefix = Some(prefix);
        result
    }
}

impl<'a> Integration<'a> {
    pub(in super::super) fn reintegrate(
        &mut self,
        electrical: &Electrical<'a>,
        updates: &ControlRun<'a, '_, '_>,
        time: f64,
        interval: &Interval,
        target: f64,
        retry: &interval_probe::Retry,
    ) -> Result<Endpoint, Error> {
        let mut left = electrical.clone();
        let mut fresh = scratch(&self.rows, &left.devices);
        fresh.prefix = Some(Arc::new(Prefix::new(time, &self.rows, &self.blocks, retry)));
        std::mem::swap(&mut self.rows, &mut fresh);
        let mut from = time;
        for part in 1..=retry.parts {
            let mut to = time + (target - time) * (f64::from(part) / f64::from(retry.parts));
            if part == retry.parts || same_clock_time(to, target) {
                to = target;
            } else if to <= from || same_clock_time(to, from) {
                continue;
            }
            let mut endpoint = self.trial(&left, updates, from, interval, to)?;
            if to == target || endpoint.boundary.natural().is_some() || !self.crossings.is_empty() {
                // No trial from the abandoned future can seed acceptance.
                // Keep the normal factor cache and publish just x and history.
                endpoint.reuse_trial = false;
                std::mem::swap(&mut self.rows, &mut fresh);
                self.rows.x.copy_from_slice(&fresh.x);
                self.rows.history.copy_from_slice(&fresh.history);
                if updates.observing {
                    let observe = self
                        .observe_rows
                        .get_or_insert_with(|| scratch(&self.rows, &left.devices));
                    observe.prefix = fresh.prefix.clone();
                    self.probe_rows.prefix = fresh.prefix;
                }
                return Ok(endpoint);
            }
            let mut prefix = self.rows.prefix.take().unwrap();
            Arc::get_mut(&mut prefix)
                .unwrap()
                .save(to, &self.rows, &left.devices);
            self.rows.prefix = Some(prefix);
            left.x.copy_from_slice(&self.rows.x);
            self.junction_search.start_probe = false;
            from = to;
        }
        unreachable!("last slice always reaches target")
    }

    pub(super) fn clear_prefix(&mut self) {
        self.probe_rows.prefix = None;
        if let Some(rows) = &mut self.observe_rows {
            rows.prefix = None;
        }
    }
}
