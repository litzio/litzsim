use super::variables::parameter_path;
use super::{Error, TRANSFER_FUNCTION_KIND, part_definition};
use serde_json::Value;
use std::collections::BTreeMap;

/// v22 polynomial evaluation retains its original limit and rounding.
pub(super) const LEGACY_ORDER: usize = 3;
pub(crate) const MAX_ORDER: usize = MAX_EXPRESSION_ORDER;
/// Both intermediate polynomials in an s-expression must fit.
pub(super) const MAX_EXPRESSION_ORDER: usize = 8;
pub(super) const INITIAL_STATE: &str = "initialState";

/// A continuous transfer function normalized to a monic denominator,
/// `H(s) = d + (cₙ₋₁sⁿ⁻¹ + … + c₀)/(sⁿ + aₙ₋₁sⁿ⁻¹ + … + a₀)`, for the
/// controllable canonical realization `x₁' = x₂, …, xₙ' = u − Σaᵢxᵢ₊₁`,
/// `y = Σcᵢxᵢ₊₁ + d·u`.
#[derive(Debug, PartialEq)]
pub(crate) struct TransferFunction {
    /// a₀ … aₙ₋₁.
    pub(crate) a: Vec<f64>,
    /// c₀ … cₙ₋₁.
    pub(crate) c: Vec<f64>,
    pub(crate) d: f64,
    /// x₁ … xₙ. Zero when the file omits `initialState`.
    pub(crate) initial_state: Vec<f64>,
}

impl TransferFunction {
    /// Validate a part's `numerator`, `denominator` and optional
    /// `initialState`, each stored as an array of finite numbers.
    pub(crate) fn read(id: &str, parameters: &BTreeMap<String, Value>) -> Result<Self, Error> {
        let domain = |key: &str, message: String| {
            Error::invalid(id, message).at("domain", parameter_path(id, key))
        };
        let definition = part_definition(TRANSFER_FUNCTION_KIND).expect("defined part");
        if let Some(key) = parameters
            .keys()
            .find(|key| !definition.arrays.iter().any(|(name, _)| name == key))
        {
            return Err(domain(key, format!("unknown parameter: {key}")));
        }
        let array = |key: &str| {
            parameters
                .get(key)
                .map(|value| stored_numbers(id, key, value))
                .transpose()
        };
        let required = |key: &str, other: &str| {
            array(key)?.ok_or_else(|| {
                domain(key, format!("missing parameter: {key}")).related_parameter(id, other)
            })
        };
        let numerator = required("numerator", "denominator")?;
        let denominator = required("denominator", "numerator")?;
        let Some(order) = denominator.len().checked_sub(1).filter(|&order| order > 0) else {
            return Err(domain(
                "denominator",
                format!(
                    "denominator must have order 1 to {MAX_ORDER} (2 to {} coefficients); use a gain for a constant",
                    MAX_ORDER + 1
                ),
            ));
        };
        if order > MAX_ORDER {
            return Err(domain(
                "denominator",
                format!(
                    "denominator order {order} exceeds {MAX_ORDER}; connect transfer functions in series"
                ),
            ));
        }
        let lead = denominator[0];
        if lead == 0.0 {
            return Err(domain(
                "denominator",
                "denominator leading coefficient must be nonzero".into(),
            )
            .related_path(format!("{}/0", parameter_path(id, "denominator"))));
        }
        if numerator.is_empty() {
            return Err(domain(
                "numerator",
                "numerator must have at least one coefficient".into(),
            ));
        }
        if numerator.len() > denominator.len() {
            return Err(domain(
                "numerator",
                format!(
                    "numerator order {} exceeds denominator order {order}",
                    numerator.len() - 1
                ),
            )
            .related_parameter(id, "denominator"));
        }
        // Coefficients of s⁰ … sⁿ divided by the leading denominator coefficient.
        let ascending = |coefficients: &[f64], power: usize| {
            coefficients
                .len()
                .checked_sub(power + 1)
                .map_or(0.0, |index| coefficients[index] / lead)
        };
        let a: Vec<_> = (0..order).map(|i| ascending(&denominator, i)).collect();
        let d = ascending(&numerator, order);
        let c: Vec<_> = (0..order)
            .map(|i| ascending(&numerator, i) - d * a[i])
            .collect();
        if !a
            .iter()
            .chain(&c)
            .chain([&d])
            .all(|value| value.is_finite())
        {
            let mut error = Error::invalid(
                id,
                "coefficients overflow when divided by the leading denominator coefficient",
            )
            .at("nonFinite", parameter_path(id, "denominator"));
            for (key, len) in [
                ("numerator", numerator.len()),
                ("denominator", denominator.len()),
            ] {
                for index in 0..len {
                    error = error.related_path(format!("{}/{index}", parameter_path(id, key)));
                }
            }
            return Err(error);
        }
        let initial_state = match array(INITIAL_STATE)? {
            None => vec![0.0; order],
            Some(state) if state.len() == order => state,
            Some(_) => {
                return Err(domain(
                    INITIAL_STATE,
                    format!(
                        "initialState must have {order} values for denominator order {order}, or be omitted"
                    ),
                ).related_parameter(id, "denominator"));
            }
        };
        Ok(Self {
            a,
            c,
            d,
            initial_state,
        })
    }

    pub(crate) fn order(&self) -> usize {
        self.a.len()
    }
}

pub(super) fn stored_numbers(id: &str, key: &str, value: &Value) -> Result<Vec<f64>, Error> {
    value
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .map(|item| item.as_f64().filter(|number| number.is_finite()))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| {
            Error::invalid(id, format!("{key} must be an array of finite numbers"))
                .at("domain", parameter_path(id, key))
        })
}

/// An edited number array: a JSON array, or text with the numbers separated
/// by spaces or commas. None clears an optional array (null or blank text).
pub(super) fn edited_numbers(id: &str, key: &str, value: &Value) -> Result<Option<Value>, Error> {
    let numbers = match value {
        Value::Null => return Ok(None),
        Value::String(text) => {
            let words: Vec<_> = text
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|word| !word.is_empty())
                .collect();
            if words.is_empty() {
                return Ok(None);
            }
            words
                .into_iter()
                .map(|word| word.parse::<f64>().ok().filter(|number| number.is_finite()))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| {
                    Error::invalid(
                        id,
                        format!("{key} must be finite numbers separated by spaces or commas"),
                    )
                })?
        }
        _ => stored_numbers(id, key, value)?,
    };
    Ok(Some(numbers.into()))
}
