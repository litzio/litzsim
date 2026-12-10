use super::Waveform;
use crate::circuit::{DIGITAL_PWM_KIND, Document};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Definition {
    pub id: Option<String>,
    pub name: Option<String>,
    pub channel: String,
    pub metric: Metric,
    pub window: Window,
    pub limit: Option<Limit>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Metric {
    Average,
    Rms,
    Minimum,
    Maximum,
    Ripple,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Window {
    Time {
        from_s: f64,
        to_s: f64,
    },
    Full,
    LastCycles {
        #[serde(rename = "referencePart")]
        reference_part: String,
        count: i64,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub op: Comparison,
    pub value: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Comparison {
    Lte,
    Gte,
}

#[derive(Serialize)]
pub struct ResultRow<'a> {
    pub id: Option<&'a str>,
    pub name: Option<&'a str>,
    pub channel: &'a str,
    pub metric: Metric,
    pub value: Option<f64>,
    pub unit: Option<&'a str>,
    pub from_s: Option<f64>,
    pub to_s: Option<f64>,
    pub reference: Option<Reference<'a>>,
    pub status: Status,
}

#[derive(Serialize)]
pub struct Reference<'a> {
    pub part: &'a str,
    pub kind: &'a str,
    #[serde(rename = "frequency_Hz")]
    pub frequency: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Measured,
    Passed,
    Failed,
    WindowOutsideRecording,
    MissingChannel,
    MissingReference,
    UnsupportedReference,
    MissingReferenceData,
    InvalidWindow,
    NonFiniteValue,
}

impl Waveform {
    /// Evaluate each definition independently against the original recorded rows.
    /// The optional document must be the circuit snapshot used to produce them.
    pub fn evaluate_measurements<'a>(
        &'a self,
        definitions: &'a [Definition],
        snapshot: Option<&'a Document>,
    ) -> Vec<ResultRow<'a>> {
        let circuit = snapshot.map(|document| document.numeric().circuit());
        let last = self.rows().len() - 1;
        let (start, end) = (self.row(0)[0], self.row(last)[0]);
        definitions
            .iter()
            .map(|definition| {
                let mut result = ResultRow {
                    id: definition.id.as_deref(),
                    name: definition.name.as_deref(),
                    channel: &definition.channel,
                    metric: definition.metric,
                    value: None,
                    unit: None,
                    from_s: None,
                    to_s: None,
                    reference: None,
                    status: Status::MissingChannel,
                };
                let Some(column) = self
                    .channels
                    .iter()
                    .position(|ch| ch.name == definition.channel)
                else {
                    return result;
                };
                let unit = &self.channels[column].unit;
                result.unit = Some(match (definition.metric, unit.as_str()) {
                    (Metric::Ripple, "V") => "Vpp",
                    (_, unit) => unit,
                });

                let (from, to) = match &definition.window {
                    Window::Time { from_s, to_s } if from_s.is_finite() && to_s.is_finite() => {
                        (from_s.min(*to_s), from_s.max(*to_s))
                    }
                    Window::Full => (start, end),
                    Window::LastCycles {
                        reference_part,
                        count,
                    } if *count > 0 => {
                        let Some(circuit) = circuit else {
                            result.status = Status::MissingReferenceData;
                            return result;
                        };
                        let Some(part) = circuit.parts.get(reference_part) else {
                            result.status = Status::MissingReference;
                            return result;
                        };
                        let frequency = match part.kind.as_str() {
                            "pwm" | "dutyPwm" | DIGITAL_PWM_KIND | "carrier" | "sine" => part
                                .parameters["frequency_Hz"]
                                .as_f64()
                                .filter(|hz| *hz > 0.0),
                            _ => None,
                        };
                        result.reference = Some(Reference {
                            part: reference_part,
                            kind: &part.kind,
                            frequency,
                        });
                        let Some(frequency) = frequency else {
                            result.status = Status::UnsupportedReference;
                            return result;
                        };
                        let from = end - *count as f64 / frequency;
                        if from == end {
                            result.status = Status::InvalidWindow;
                            return result;
                        }
                        (from, end)
                    }
                    _ => {
                        result.status = Status::InvalidWindow;
                        return result;
                    }
                };
                if from < start || to > end {
                    result.status = Status::WindowOutsideRecording;
                    return result;
                }
                result.from_s = Some(from);
                result.to_s = Some(to);
                let (average, rms, minimum, maximum) = self.interval(column, from, to);
                let value = match definition.metric {
                    Metric::Average => average,
                    Metric::Rms => rms,
                    Metric::Minimum => minimum,
                    Metric::Maximum => maximum,
                    Metric::Ripple => maximum - minimum,
                };
                if !value.is_finite() {
                    result.status = Status::NonFiniteValue;
                    return result;
                }
                result.value = Some(value);
                result.status = match &definition.limit {
                    None => Status::Measured,
                    Some(Limit {
                        op: Comparison::Lte,
                        value: limit,
                    }) if value <= *limit => Status::Passed,
                    Some(Limit {
                        op: Comparison::Gte,
                        value: limit,
                    }) if value >= *limit => Status::Passed,
                    Some(_) => Status::Failed,
                };
                result
            })
            .collect()
    }
}
