//! Large current changes between the two recorded rows of a single instant.
use super::{BTreeMap, Deserialize, Serialize, Warning};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurrentJumpSample {
    pub time_s: f64,
    #[serde(rename = "left_A")]
    pub left_a: f64,
    #[serde(rename = "right_A")]
    pub right_a: f64,
    /// Time to the next recorded row. The final pair has no such interval.
    #[serde(rename = "nextInterval_s", skip_serializing_if = "Option::is_none")]
    pub next_interval_s: Option<f64>,
}

/// One summary per recorded device, independent of the number of transitions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurrentJump {
    pub count: u64,
    pub first: CurrentJumpSample,
    /// Earliest occurrence of the largest absolute right-side current.
    pub peak: CurrentJumpSample,
}

impl CurrentJump {
    pub(super) fn observe(
        jumps: &mut BTreeMap<usize, Self>,
        device: usize,
        sample: CurrentJumpSample,
    ) {
        if sample.right_a.abs() <= 1_000.0 * sample.left_a.abs().max(1.0) {
            return;
        }
        let jump = jumps.entry(device).or_insert(Self {
            count: 0,
            first: sample,
            peak: sample,
        });
        jump.count += 1;
        if sample.right_a.abs() > jump.peak.right_a.abs() {
            jump.peak = sample;
        }
    }

    pub(super) fn warning(self, id: &str, step: f64) -> Warning {
        let sample = |s: CurrentJumpSample| {
            format!(
                "at {:.6e} s ({:.6e} A to {:.6e} A)",
                s.time_s, s.left_a, s.right_a
            )
        };
        let mut message = format!("{id} current jumped {}.", sample(self.first));
        if self.count > 1 {
            message.push_str(&format!(
                " Across {} jumps, the largest post-transition magnitude was recorded {}.",
                self.count,
                sample(self.peak)
            ));
        }
        message.push_str(" This row can substantially change the mean and RMS.");
        Warning {
            code: "currentJump".into(),
            basis: None,
            message,
            part_ids: vec![id.into()],
            current_jump: Some(Box::new(self)),
            time_constant_s: None,
            frequency_hz: None,
            recommended_step_s: None,
            time_step_s: step,
        }
    }
}

#[test]
fn strict_floor_and_magnitude_keep_the_first_and_the_earliest_peak() {
    let mut jumps = BTreeMap::new();
    for (i, (left_a, right_a)) in [
        (0.25, -1_000.0),
        (-2.0, 2_000.0),
        (0.0, 1_000.0_f64.next_up()),
        (2.0, -2_100.0),
        (0.0, 2_100.0),
        (-3.0, 2_999.0),
    ]
    .into_iter()
    .enumerate()
    {
        CurrentJump::observe(
            &mut jumps,
            0,
            CurrentJumpSample {
                time_s: i as f64,
                left_a,
                right_a,
                next_interval_s: Some(1.0),
            },
        );
    }
    let jump = &jumps[&0];
    assert_eq!(jump.count, 3);
    assert_eq!(jump.first.time_s, 2.0);
    assert_eq!(jump.peak.time_s, 3.0);
    assert_eq!(jump.peak.right_a, -2_100.0);
}
