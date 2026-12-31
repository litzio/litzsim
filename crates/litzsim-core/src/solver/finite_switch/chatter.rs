//! Count how often the accepted output of each comparator changes within one
//! applied step. Nothing here feeds back into the solution.
use super::*;

/// Edges of one comparator in one applied step that are reported as chatter.
/// A comparator that switches at frequency f has 2 f h edges in a step h, so
/// this is 2,500 switching periods per step. The examples have at most 2 edges,
/// and hysteretic current control with 2% ripple and h = 50 us has 249.
/// Feedback without hysteresis has 210,000 to 260,000 edges for any h from
/// 100 ps to 10 us, and 96,000 where a carrier interrupts it. (#987)
const CHATTER_EDGES: u32 = 5_000;

#[derive(Clone)]
struct Tally {
    output: usize,
    /// The last accepted output, or `None` before the first one.
    level: Option<f64>,
    step: u64,
    edges: u32,
}

#[derive(Clone)]
pub(super) struct Chatter {
    /// Comparators without a warning yet, so each is reported once.
    unreported: Vec<Tally>,
    pub warnings: Vec<Warning>,
    pub abort_on_chatter: bool,
}

impl Chatter {
    pub fn new(control: Option<&Control>) -> Self {
        let outputs = control.map_or(&[][..], Control::comparator_outputs);
        Self {
            unreported: outputs
                .iter()
                .map(|&output| Tally {
                    output,
                    level: None,
                    step: 0,
                    edges: 0,
                })
                .collect(),
            warnings: Vec::new(),
            abort_on_chatter: false,
        }
    }

    /// Compare the outputs accepted at `time` with the previous ones. This also
    /// sees a comparator that only follows another one and has no crossing of
    /// its own. The observer of the run hears of chatter as soon as it is found.
    pub fn update(
        &mut self,
        control: &Control,
        time: f64,
        step: f64,
        wave: &Waveform,
    ) -> Result<(), Error> {
        let current = (time / step) as u64;
        let warnings = &mut self.warnings;
        self.unreported.retain_mut(|tally| {
            let level = control.signal_value(tally.output);
            let before = tally.level.replace(level);
            if before.is_none_or(|before| before == level) {
                return true;
            }
            if tally.step != current {
                tally.step = current;
                tally.edges = 0;
            }
            tally.edges += 1;
            if tally.edges < CHATTER_EDGES {
                return true;
            }
            let id = control.block_id(tally.output);
            let warning = Warning {
                code: "comparatorChatter".into(),
                basis: None,
                message: format!(
                    "Comparator {id} switched {CHATTER_EDGES} times within one time step at {time:.4e} s. Check the size of the modulating signal, sampling and hysteresis."
                ),
                part_ids: vec![id.into()],
                current_jump: None,
                time_constant_s: None,
                frequency_hz: None,
                recommended_step_s: None,
                time_step_s: step,
            };
            wave.publish_notice(serde_json::json!(&warning));
            warnings.push(warning);
            false
        });
        if self.abort_on_chatter
            && let Some(warning) = warnings.first()
        {
            let mut error = Error::new("comparatorChatter", &warning.message)
                .with_hint("Reduce the AC perturbation amplitude or check comparator hysteresis.");
            error.target_id = warning.part_ids.first().cloned();
            return Err(error);
        }
        Ok(())
    }
}
