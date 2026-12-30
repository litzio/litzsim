use super::*;
use solver::ac::Segment;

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
    peak: f64,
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
                peak: self.peak
                    * if r.hz.len() == 1 {
                        0.5
                    } else {
                        2. / (r.hz.len() as f64).sqrt()
                    },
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
                        .map(|scale| self.start.stream.fork(t.peak * scale, r.hz))
                        .into();
                } else {
                    t.from = t.streams[0].time()
                }
                t.end = t.from + 2. * r.width + t.gap;
                let aligned = (r.width / dt - (r.width / dt).round()).abs() < 1e-6;
                let until = if aligned && !self.plan.edge_rows {
                    (t.end / dt).round() * dt
                } else {
                    ((t.end / dt).ceil() + 1.) * dt
                };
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
                .inspect(&startup::right_rows(&part.wave), self.plan.dt);
            for l in limit {
                if !limits.iter().any(|v: &Value| v["blockId"] == l["blockId"]) {
                    limits.push(l)
                }
            }
            changed |= mode != self.start.mode;
        }
        let periodic_tone = self.period.is_some() && r.band.is_none();
        let mut spectra = vec![Spectrum::default(); r.hz.len()];
        for (i, pair) in segments.chunks_exact(2).enumerate() {
            for (j, from) in [t.end - r.width, t.from].into_iter().enumerate() {
                check(self.stop)?;
                spectrum::project(
                    &mut spectra,
                    pair,
                    s,
                    &spectrum::Window {
                        hz: r.hz,
                        from,
                        width: r.width,
                        hann: periodic_tone || self.start.taper,
                        dt: self.plan.dt,
                    },
                    2 * i + j,
                    self.plan.feedback.as_ref(),
                    self.plan.edge_rows,
                )?;
            }
        }
        let mut unsettled = false;
        let mut amplitude = false;
        for data in &spectra {
            // Other responses use their own deltas on projection. They must
            // not change the excitation or windows of the requested pair.
            let reading = data.read(s, &s.selected, t.peak, periodic_tone);
            unsettled |= reading.reasons.contains(&"unsettled");
            amplitude |= reading.reasons.contains(&"amplitude");
        }
        let hit = !limits.is_empty();
        let contact = hit || changed;
        if !contact
            && unsettled
            && t.extensions < 5
            && (t.extensions == 0 || t.end - self.start.stream.time() < 0.1 - 1e-12)
        {
            t.extensions += 1;
            return Ok(());
        }
        if (contact || amplitude) && t.reductions < 3 {
            t.peak /= if contact { 8. } else { 2. };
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
        for (&hz, components) in r.hz.iter().zip(spectra) {
            let mut reading = components.read(s, &s.selected, t.peak, periodic_tone);
            if self.period.is_some() {
                reading.reason("periodic")
            }
            if hz > s.recommended_max_hz {
                reading.warnings.push("aboveRecommendedBand")
            }
            if hit {
                reading.reason("limit")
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
                peak: t.peak,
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
