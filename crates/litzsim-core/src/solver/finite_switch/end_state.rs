//! Stored quantities at the last accepted right limit, independent of the recorder.
use super::*;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EndState {
    #[serde(rename = "time_s")]
    pub time_s: f64,
    events_processed: bool,
    on_grid: bool,
    storage: Vec<Stored>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stored {
    part_path: String,
    kind: String,
    unit: String,
    direction: String,
    value: f64,
}

impl Variable {
    fn fields(self) -> (PartKind, &'static str, &'static str, &'static str) {
        match self {
            Self::Current => (PartKind::Inductor, "initialCurrent_A", "A", "p->n"),
            Self::Voltage => (PartKind::Capacitor, "initialVoltage_V", "V", "p-n"),
        }
    }
}

/// Only a complete, unbranched transient has an end state. In particular, a
/// canceled solve can return a limit report but never returns these values.
pub fn simulate_with_end_state(
    document: &Document,
    limits: &mut Option<LimitReport>,
    should_stop: impl FnMut(f64) -> bool,
) -> Result<(ResultWave, EndState), Error> {
    let flat = document.flatten()?;
    let (state, wave) = transient(flat.numeric(), None, None, limits, should_stop)?;
    let storage = state
        .electrical
        .devices
        .iter()
        .filter_map(|device| {
            let stored = device.storage()?;
            let (kind, _, unit, direction) = stored.variable.fields();
            Some(Stored {
                part_path: device.id.into(),
                kind: kind.as_str().into(),
                unit: unit.into(),
                direction: direction.into(),
                value: stored.state,
            })
        })
        .collect();
    let end = EndState {
        time_s: state.events.time,
        events_processed: true,
        on_grid: state.events.on_grid,
        storage,
    };
    Ok((finish((state, wave)), end))
}
