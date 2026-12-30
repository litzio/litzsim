use super::*;

pub(super) struct Session<'a> {
    pub start: Start<'a>,
    pub watch: Watch,
    pub plan: &'a Plan<'a>,
    pub period: Option<f64>,
    pub peak: f64,
    pub stop: &'a Stop<'a>,
}

#[derive(Clone, Copy)]
pub(super) struct Request<'a> {
    pub hz: &'a [f64],
    pub width: f64,
    pub band: Option<&'static str>,
    pub source: &'static str,
}

struct Trial<'a> {
    request: Request<'a>,
    peaks: Vec<f64>,
    raised: bool,
    reductions: usize,
    extensions: usize,
    streams: Vec<Stream<'a>>,
    samples: Vec<Sample>,
    from: f64,
    gap: f64,
    end: f64,
}

impl Session<'_> {
    fn duration(&self, t: f64) -> f64 {
        let hz = self.plan.reference;
        ((t * hz - 1e-9).ceil() / hz / self.plan.dt).round().max(1.) * self.plan.dt
    }

    pub fn batch(&self, requests: &[Request]) -> Result<Vec<Sample>, Error> {
        let mut trials: Vec<_> = requests
            .iter()
            .map(|&r| Trial {
                request: r,
                raised: false,
                peaks: vec![
                    self.peak
                        * if r.hz.len() == 1 {
                            0.5
                        } else {
                            2. / (r.hz.len() as f64).sqrt()
                        };
                    r.hz.len()
                ],
                reductions: 0,
                extensions: 0,
                streams: vec![],
                samples: vec![],
                from: 0.,
                gap: self.period.unwrap_or_else(|| self.duration(0.001)),
                end: 0.,
            })
            .collect();
        let dt = self.plan.dt;
        let warm = self.start.stream.time();
        loop {
            check(self.stop)?;
            let mut work = vec![];
            for t in trials.iter_mut().filter(|t| t.samples.is_empty()) {
                let r = t.request;
                if t.streams.is_empty() {
                    let wait = if warm < 0.008 - 1e-12 || (r.band.is_none() && r.hz[0] >= 5000.) {
                        0.003
                    } else if r.band.is_some() {
                        0.008
                    } else {
                        0.011
                    };
                    t.from = warm + self.period.unwrap_or_else(|| self.duration(wait));
                    t.streams = [1., -1., 0.5, -0.5]
                        .map(|scale| self.start.stream.fork(scale, r.hz, &t.peaks))
                        .into();
                } else {
                    t.from = t.streams[0].time()
                }
                t.end = t.from + 2. * r.width + t.gap;
                let until = ((t.end / dt).ceil() + 2.) * dt;
                self.plan.check_change(until)?;
                work.extend(t.streams.drain(..).map(|s| (s, until)));
            }
            if work.is_empty() {
                break;
            }
            let mut pending = work.into_iter();
            let mut solved = Vec::new();
            while pending.len() > 0 {
                check(self.stop)?;
                let stop = self.stop;
                std::thread::scope(|scope| -> Result<(), Error> {
                    let tasks = pending
                        .by_ref()
                        .take(self.plan.jobs)
                        .map(|(s, end)| scope.spawn(move || s.run(end, stop)))
                        .collect::<Vec<_>>();
                    for task in tasks {
                        solved.push(
                            task.join().map_err(|_| {
                                Error::new("simulationFailed", "AC worker failed")
                            })??,
                        )
                    }
                    Ok(())
                })?;
            }
            let mut results = solved.into_iter();
            for t in trials.iter_mut().filter(|t| t.samples.is_empty()) {
                let (streams, segments): (Vec<_>, Vec<_>) = results.by_ref().take(4).unzip();
                t.streams = streams;
                check(self.stop)?;
                self.inspect(t, &segments)?;
            }
        }
        Ok(trials.into_iter().flat_map(|t| t.samples).collect())
    }

    fn inspect(&self, t: &mut Trial, segments: &[Segment]) -> Result<(), Error> {
        let s = self.plan.selection;
        let r = t.request;
        let mut limits = vec![];
        let mut changed = false;
        for part in segments {
            let (limit, mode) = self
                .watch
                .inspect(&part.wave.rows().collect::<Vec<_>>(), self.plan.dt);
            for l in limit {
                if !limits.iter().any(|v: &Value| v["blockId"] == l["blockId"]) {
                    limits.push(l)
                }
            }
            changed |= mode != self.start.mode;
        }
        let periodic_tone = self.period.is_some()
            && (r.band.is_none()
                || r.hz.iter().any(|f| {
                    let cycles = f * r.width;
                    (cycles - cycles.round()).abs() > 1e-8
                }));
        let stop = self.stop;
        let hann = periodic_tone || self.start.taper;
        let dt = self.plan.dt;
        let feedback = self.plan.feedback.as_ref();
        let windows = [t.end - r.width, t.from];
        let project = |slot: usize| {
            check(stop)?;
            let mut data = vec![Spectrum::default(); r.hz.len()];
            let offset = 2 * (slot / 2);
            spectrum::project(
                &mut data,
                &segments[offset..offset + 2],
                s,
                &spectrum::Window {
                    hz: r.hz,
                    from: windows[slot % 2],
                    width: r.width,
                    hann,
                    dt,
                },
                slot,
                feedback,
            )?;
            Ok::<_, Error>(data)
        };
        // The two sizes and two windows are independent. Keep reduction
        // order within each integral and respect the solver's job limit.
        let mut spectra = vec![Spectrum::default(); r.hz.len()];
        for slots in [0, 1, 2, 3].chunks(self.plan.jobs) {
            std::thread::scope(|scope| -> Result<(), Error> {
                let tasks = slots
                    .iter()
                    .map(|&slot| scope.spawn(move || project(slot)))
                    .collect::<Vec<_>>();
                for (&slot, task) in slots.iter().zip(tasks) {
                    let data = task
                        .join()
                        .map_err(|_| Error::new("simulationFailed", "AC projection failed"))??;
                    for (out, one) in spectra.iter_mut().zip(data) {
                        out.merge(one, slot);
                    }
                }
                Ok(())
            })?;
        }
        let contact = !limits.is_empty() || changed;
        let mut weak = vec![false; r.hz.len()];
        if let Some(pin) = &s.modulator {
            let window = spectrum::Window {
                hz: r.hz,
                from: t.end - r.width,
                width: r.width,
                hann: periodic_tone || self.start.taper,
                dt: self.plan.dt,
            };
            let mut ratios = vec![0_f64; r.hz.len()];
            for pair in segments.chunks_exact(2) {
                let (a, b) = (&pair[0].holds, &pair[1].holds);
                let (tones, _) = spectrum::held(a, b, &window, false).ok_or_else(unavailable)?;
                let cycles = a.len().saturating_sub(1);
                if cycles == 0 {
                    return Err(unavailable());
                }
                let carrier = cycles as f64 / (a[cycles].0 - a[0].0);
                for ((ratio, &hz), [x, y]) in ratios.iter_mut().zip(r.hz).zip(tones) {
                    // A sinusoidal frequency command moves a switching edge by
                    // df/(2*pi*f*carrier) seconds. Test both excitation sizes
                    // against the same fraction of a solver step.
                    let unit = if pin.ends_with(".frequency") {
                        hz
                    } else {
                        1_f64.to_degrees()
                    };
                    let floor = 0.5 * self.plan.dt * carrier * unit;
                    *ratio = ratio.max(floor / x.hypot(y));
                }
            }
            for (flag, &ratio) in weak.iter_mut().zip(&ratios) {
                *flag = ratio > 1.;
            }
            if !contact && !t.raised && t.reductions == 0 && weak.contains(&true) {
                for (peak, ratio) in t.peaks.iter_mut().zip(ratios) {
                    if ratio > 1. {
                        *peak *= (1.1 * ratio).min(64.);
                    }
                }
                t.raised = true;
                t.extensions = 0;
                t.streams.clear();
                return Ok(());
            }
        }
        let mut unsettled = false;
        let mut amplitude = false;
        for (data, &peak) in spectra.iter().zip(&t.peaks) {
            // Other responses use their own deltas on projection. They must
            // not change the excitation or windows of the requested pair.
            let reading = data.read(s, &s.selected, peak, periodic_tone);
            unsettled |= reading.reasons.contains(&"unsettled");
            amplitude |= reading.reasons.contains(&"amplitude");
        }
        let hit = !limits.is_empty();
        if !contact
            && unsettled
            && t.extensions < 5
            && (t.extensions == 0 || t.end - self.start.stream.time() < 0.1 - 1e-12)
        {
            t.extensions += 1;
            return Ok(());
        }
        if (contact || amplitude) && t.reductions < 3 {
            for peak in &mut t.peaks {
                *peak /= if contact { 8. } else { 2. };
            }
            t.reductions += 1;
            t.extensions = 0;
            t.streams.clear();
            return Ok(());
        }
        let mut warnings = vec![];
        for w in t.streams.drain(..).flat_map(Stream::warnings) {
            if !warnings.contains(&w) {
                warnings.push(w)
            }
        }
        for (((&hz, components), &peak), sensitive) in
            r.hz.iter().zip(spectra).zip(&t.peaks).zip(weak)
        {
            let mut reading = components.read(s, &s.selected, peak, periodic_tone);
            if self.period.is_some() {
                reading.reason("periodic")
            }
            if hz > s.recommended_max_hz {
                reading.warnings.push("aboveRecommendedBand")
            }
            if hit {
                reading.reason("limit")
            }
            if sensitive {
                reading.reason("amplitude");
                reading.warnings.push("gridSensitivity")
            }
            if changed {
                reading.reason("amplitude");
                reading.warnings.push("conductionChanged")
            }
            t.samples.push(Sample {
                id: String::new(),
                source: r.source,
                band: r.band,
                hz,
                width: r.width,
                peak,
                solver_warnings: warnings.clone(),
                limits: limits.clone(),
                sampled_feedback: self
                    .plan
                    .feedback
                    .as_ref()
                    .map(|site| components.feedback(site, hz, &reading)),
                reading,
                components,
            });
        }
        Ok(())
    }
}
