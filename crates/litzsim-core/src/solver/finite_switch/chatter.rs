//! Count how often each comparator switches within one applied step. Only
//! accepted edges are read, and nothing here feeds back into the solution.
use super::*;

/// Edges of one comparator in one applied step that are reported as chatter.
/// A comparator that switches at frequency f has 2 f h edges in a step h, so
/// this is 2,500 switching periods per step. The examples have at most 1 edge,
/// and hysteretic current control with 2% ripple and h = 50 us has 249.
/// Feedback without hysteresis has 210,000 to 260,000 edges for any h from
/// 100 ps to 10 us, and 96,000 where a carrier interrupts it. (#987)
const CHATTER_EDGES: u32 = 5_000;

#[derive(Clone)]
struct Tally {
    output: usize,
    step: u64,
    edges: u32,
}

#[derive(Clone)]
pub(super) struct Chatter {
    /// Comparators without a warning yet, so each is reported once.
    unreported: Vec<Tally>,
    pub warnings: Vec<Warning>,
}

impl Chatter {
    pub fn new(control: Option<&Control>) -> Self {
        let outputs = control.map_or(&[][..], Control::comparator_outputs);
        Self {
            unreported: outputs
                .iter()
                .map(|&output| Tally {
                    output,
                    step: 0,
                    edges: 0,
                })
                .collect(),
            warnings: Vec::new(),
        }
    }

    pub fn count(
        &mut self,
        control: &Control,
        output: usize,
        time: f64,
        step: f64,
        wave: &Waveform,
    ) {
        let Some(index) = self.unreported.iter().position(|t| t.output == output) else {
            return;
        };
        let tally = &mut self.unreported[index];
        let current = (time / step) as u64;
        if tally.step != current {
            tally.step = current;
            tally.edges = 0;
        }
        tally.edges += 1;
        if tally.edges < CHATTER_EDGES {
            return;
        }
        self.unreported.swap_remove(index);
        let id = control.block_id(output);
        let warning = Warning {
            code: "comparatorChatter".into(),
            basis: None,
            message: format!(
                "Comparator {id} switched {CHATTER_EDGES} times within one time step at {time:.4e} s. Check the size of the modulating signal, sampling and hysteresis."
            ),
            part_ids: vec![id.into()],
            time_constant_s: None,
            frequency_hz: None,
            recommended_step_s: None,
            time_step_s: step,
        };
        wave.publish_notice(serde_json::json!(&warning));
        self.warnings.push(warning);
    }
}
