//! Paused before the pending boundary, as in BranchPoint. Each stream owns
//! its state. The coordinator clones only at a new amplitude, before spawn.
use super::*;

#[derive(Clone)]
pub(crate) struct Stream<'a> {
    state: State<'a>,
    injection: &'a str,
    reader: Option<(&'a str, Option<&'a str>)>,
    held: Option<(f64, f64)>,
}

pub(crate) struct Segment {
    pub wave: Waveform,
    pub holds: Vec<(f64, f64)>,
}

impl<'a> Stream<'a> {
    pub fn new(
        document: &'a Document,
        injection: &'a str,
        hz: f64,
        reader: Option<(&'a str, Option<&'a str>)>,
    ) -> Result<Self, Error> {
        // Compile the dependencies once, including the continuous injection.
        let mut state = initial(
            document,
            Some(AcInjection {
                block_id: injection,
                frequency_hz: hz,
                peak: 1.,
                start_s: f64::MAX,
            }),
        )?;
        // Each accepted edge adds rows to the in-memory segment. Chatter
        // can exhaust memory before even a single tick has finished.
        state.controls.chatter.abort_on_chatter = true;
        if let Some((_, Some(pi))) = reader {
            state
                .controls
                .graph
                .as_mut()
                .unwrap()
                .watch_command(pi, injection);
        }
        Ok(Self {
            state,
            injection,
            reader,
            held: None,
        })
    }

    pub fn time(&self) -> f64 {
        self.state.events.time
    }

    pub fn fork(&self, scale: f64, lines: &[f64], peaks: &[f64]) -> Self {
        let mut next = self.clone();
        next.state.controls.graph.as_mut().unwrap().excite(
            self.injection,
            self.time(),
            scale,
            lines,
            peaks,
        );
        next
    }

    pub fn run(mut self, until: f64, stop: &dyn Fn() -> bool) -> Result<(Self, Segment), Error> {
        let tick = branch_tick(
            until,
            self.state.document.stop_time_s(),
            &self.state.integration,
        )?;
        if until <= self.time() {
            return Err(Error::new("invalidGrid", "AC observation must advance"));
        }
        let mut trace = self.reader.map(|(pin, inner_pi)| CommandTrace {
            pin,
            inner_pi,
            // Keep the carry even when PWM reads a new command at the
            // first tick. Pair removes exactly that carry on concatenation.
            start: f64::NEG_INFINITY,
            samples: self.held.into_iter().collect(),
        });
        // Share the solver's callback type instead of specializing the
        // complete integration loop for the sweep's cancellation closure.
        let poll: &mut dyn FnMut(f64) -> bool = &mut |_| stop();
        let (state, wave) = advance(
            self.state,
            None,
            Some(tick),
            trace.as_mut(),
            &mut None,
            poll,
            #[cfg(test)]
            None,
        )?;
        self.state = state;
        let holds = trace.map(|t| t.samples).unwrap_or_default();
        self.held = holds.last().copied();
        Ok((self, Segment { wave, holds }))
    }

    pub fn warnings(self) -> Vec<Warning> {
        finish((self.state, Waveform::new([]))).1
    }
}

#[test]
fn ac_stream_stops_on_comparator_chatter_before_the_chunk_fills() {
    use serde_json::json;
    let mut source: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../../../../../tests/fixtures/comparator-chatter.litzsim"
    ))
    .unwrap();
    // Provide a sweep clock while keeping the trip level near 5 A.
    source["parts"]["REF"] = json!({"type":"carrier","parameters":{
        "frequency_Hz":100_000,"phase_deg":0,"amplitude_pp":0.01,"offset":5,"waveform":1
    }});
    source["parts"]["INJ"] = json!({"type":"acInjection","parameters":{}});
    source["layout"]["INJ"] = json!({"x":60,"y":60});
    source["nets"]["reference"] = json!(["REF.out", "INJ.in"]);
    source["nets"]["injected"] = json!(["INJ.out", "CMP.plus"]);
    let doc = Document::from_bytes(&serde_json::to_vec(&source).unwrap()).unwrap();
    let flat = doc.flatten().unwrap();
    let stream = Stream::new(flat.numeric(), "INJ", 1000., None).unwrap();
    let (warm, _) = stream.run(5e-6, &|| false).unwrap();
    // Keep the regression bounded even if the chatter check is removed.
    let polls = std::cell::Cell::new(0);
    let error = warm
        .fork(1., &[1000.], &[0.35])
        .run(9e-6, &|| {
            polls.set(polls.get() + 1);
            polls.get() > 30_000
        })
        .err()
        .expect("chatter should interrupt the segment");
    assert_eq!(error.code, "comparatorChatter");
    assert_eq!(error.target_id.as_deref(), Some("CMP"));
}

#[test]
fn digital_trace_follows_active_duty_at_load_not_shadow_at_isr() {
    let mut source: serde_json::Value = serde_json::from_slice(include_bytes!(
        "../../../../../examples/digital-pwm-buck.litzsim"
    ))
    .unwrap();
    source["simulation"]["stopTime_s"] = serde_json::json!(40e-6);
    let doc = Document::from_bytes(&serde_json::to_vec(&source).unwrap()).unwrap();
    let mut trace = CommandTrace {
        pin: "DPWM1.duty",
        inner_pi: None,
        start: 0.,
        samples: vec![],
    };
    let (wave, _, _) = simulate_with_command(&doc, &[], Some(&mut trace), |_| false).unwrap();
    let duty = wave
        .channels()
        .iter()
        .position(|c| c.name == "DPWM1_duty")
        .unwrap();
    let mut changes = vec![];
    for row in wave.rows() {
        let value = row[duty];
        if changes.last().map(|&(_, v)| v) != Some(value) {
            changes.push((row[0], value));
        }
    }
    assert!(changes.len() > 1);
    assert_eq!(trace.samples.len(), changes.len());
    for ((t, x), (at, active)) in trace.samples.into_iter().zip(changes) {
        assert!(same_clock_time(t, at));
        assert_eq!(x.to_bits(), active.to_bits());
    }
}

#[test]
fn pausing_before_on_and_after_a_pwm_tick_preserves_both_limits() {
    let source = Document::from_bytes(include_bytes!(
        "../../../../../examples/buck-ac-sweep.litzsim"
    ))
    .unwrap();
    let flat = source.flatten().unwrap();
    let doc = flat.numeric();
    let stream = Stream::new(doc, "INJ", 100., Some(("PWM.duty", None))).unwrap();
    let h = stream.state.integration.applied_s;
    let at = |n: f64| ((n * 1e-4 / h).round()) * h;
    let (warm, _) = stream.run(at(2.), &|| false).unwrap();
    for shift in [-h, 0., h] {
        let until = at(4.) + shift;
        let run = || warm.fork(1., &[100., 300., 500.], &[0.001; 3]);
        let (_, all) = run().run(at(6.), &|| false).unwrap();
        let (resume, left) = run().run(until, &|| false).unwrap();
        let (_, right) = resume.run(at(6.), &|| false).unwrap();
        assert_eq!(right.holds.first(), left.holds.last());
        assert!(
            all.holds
                .iter()
                .eq(left.holds.iter().chain(right.holds.iter().skip(1)))
        );
        assert!(
            all.wave.rows().flatten().map(|x| x.to_bits()).eq(left
                .wave
                .rows()
                .chain(right.wave.rows())
                .flatten()
                .map(|x| x.to_bits()))
        );
    }
}
