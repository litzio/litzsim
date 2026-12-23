use super::variables::parameter_path;
use super::{Error, PartKind, math_block};
use serde_json::Value;
use std::collections::BTreeMap;

const INPUTS: &str = "inputs";
pub(super) const ICON_SHAPE: &str = "iconShape";

/// The inputs and icon shape a new sum or multiply block starts with.
pub(super) fn default_parameters(kind: PartKind) -> BTreeMap<String, Value> {
    let (inputs, shape) = if kind == PartKind::Multiply {
        ("**", "rectangular")
    } else {
        ("|+-", "round")
    };
    product_parameters(inputs, shape)
}

pub(super) fn product_parameters(inputs: &str, shape: &str) -> BTreeMap<String, Value> {
    BTreeMap::from([
        (INPUTS.into(), inputs.into()),
        (ICON_SHAPE.into(), shape.into()),
    ])
}

/// The operator of each numbered input of a sum (`+`, `-`) or a multiply block
/// (`*`, `/`). `|` leaves an empty slot on the symbol.
pub(crate) struct InputList {
    pub(crate) product: bool,
    slots: Vec<u8>,
    pub(crate) round: bool,
}

impl InputList {
    pub(crate) fn supports(kind: PartKind) -> bool {
        matches!(kind, PartKind::Sum | PartKind::Multiply)
    }

    pub(crate) fn read(
        kind: PartKind,
        id: &str,
        parameters: &BTreeMap<String, Value>,
    ) -> Result<Self, Error> {
        let product = kind == PartKind::Multiply;
        let operators = if product { b"*/" } else { b"+-" };
        let inputs = parameters
            .get(INPUTS)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let slots = if !inputs.is_empty() && inputs.bytes().all(|slot| slot.is_ascii_digit()) {
            inputs
                .parse::<u16>()
                .ok()
                .filter(|&count| count > 0)
                .map(|count| vec![operators[0]; usize::from(count)])
        } else if u16::try_from(inputs.len()).is_ok()
            && inputs
                .bytes()
                .all(|slot| slot == b'|' || operators.contains(&slot))
            && inputs.bytes().any(|slot| slot != b'|')
        {
            Some(inputs.as_bytes().to_vec())
        } else {
            None
        }
        .ok_or_else(|| {
            if product {
                Error::invalid(id, "inputs must be a list of *, /, | with at least one * or /, or a positive integer (up to 65535 slots)")
                    .at("inputOperators", parameter_path(id, INPUTS))
            } else {
                Error::invalid(id, "inputs must be a list of +, -, | with at least one sign, or a positive integer (up to 65535 slots)")
            }
        })?;
        let round = match parameters.get(ICON_SHAPE).and_then(Value::as_str) {
            Some("round") => true,
            Some("rectangular") => false,
            _ => return Err(Error::invalid(id, "iconShape must be round or rectangular")),
        };
        if let Some(key) = parameters
            .keys()
            .find(|key| !matches!(key.as_str(), INPUTS | ICON_SHAPE))
        {
            return Err(Error::invalid(id, format!("unknown parameter: {key}")));
        }
        Ok(Self {
            product,
            slots,
            round,
        })
    }

    /// The operator of each input, in terminal order.
    pub(crate) fn operators(&self) -> impl Iterator<Item = u8> + '_ {
        self.slots.iter().copied().filter(|&slot| slot != b'|')
    }

    /// The sign of each input of a sum.
    pub(crate) fn signs(&self) -> impl Iterator<Item = f64> + '_ {
        self.operators()
            .map(|operator| if operator == b'-' { -1.0 } else { 1.0 })
    }

    pub(crate) fn output_column(&self) -> i32 {
        if self.round && self.slots.len() > 4 {
            (self.slots.len() / 2) as i32
        } else {
            1
        }
    }

    pub(crate) fn rows(&self) -> i32 {
        self.slots.len() as i32
    }

    pub(crate) fn ports(&self) -> impl Iterator<Item = (u8, [i32; 2])> + '_ {
        let last = self.slots.len() - 1;
        self.slots
            .iter()
            .zip(math_block::input_offsets(self.slots.len()))
            .enumerate()
            .filter_map(move |(index, (&slot, stacked))| {
                (slot != b'|').then(|| {
                    let offset = if self.round {
                        // Spread slots over the top, left and bottom. Use a larger
                        // grid radius for dense lists so adjacent ports stay distinct.
                        let angle = std::f64::consts::PI * index as f64 / last.max(1) as f64;
                        let radius = f64::from(self.output_column());
                        [-angle.sin(), -angle.cos()].map(|unit| {
                            let distance = unit * radius;
                            (distance.abs() + 1e-10).round().copysign(distance) as i32
                        })
                    } else if self.product {
                        // Two inputs keep the output row free, like the other
                        // two-input blocks.
                        stacked
                    } else {
                        [-1, index as i32 - (self.slots.len() / 2) as i32]
                    };
                    (slot, offset)
                })
            })
    }
}
