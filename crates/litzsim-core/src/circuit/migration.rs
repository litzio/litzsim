use super::input_list::InputList;
use super::subcircuit::in_definition;
use super::{Candidates, Circuit, Error, FILE_VERSION, Part, PartKind, Point, input_list, present};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::collections::BTreeMap;

const FIRST_READABLE_VERSION: i32 = 17;
/// The type that v28 replaced with a `multiply` block whose inputs are `*/`.
pub(super) const DIVIDE: &str = "divide";

#[derive(Deserialize)]
struct Header<'a> {
    #[serde(borrow)]
    version: &'a RawValue,
}

fn invalid_json(error: serde_json::Error) -> Error {
    Error::new("invalidCircuit", error.to_string())
}

pub(super) fn upgrade(source: &[u8]) -> Result<(Cow<'_, [u8]>, Option<i32>), Error> {
    let mut bytes = Cow::Borrowed(source);
    let mut upgraded_from = None;
    loop {
        let header: Header<'_> = serde_json::from_slice(&bytes).map_err(invalid_json)?;
        let version = serde_json::from_str(header.version.get()).map_err(invalid_json)?;
        match version {
            FILE_VERSION => return Ok((bytes, upgraded_from)),
            17..=36 => {
                upgraded_from.get_or_insert(version);
                // Keep everything except the top-level version token verbatim,
                // including duplicate keys for the circuit parser to reject.
                let token = header.version.get().as_bytes();
                let start = token.as_ptr() as usize - bytes.as_ptr() as usize;
                let end = start + token.len();
                let mut next = bytes.into_owned();
                // v18 -> v19 leaves outputStart_s absent, which defaults to zero.
                // v19 -> v20 leaves DCR and on-resistance overrides at zero.
                // v20 -> v21 keeps bends and leaves routes absent.
                // v21 -> v22 adds acInjection without changing existing blocks.
                // v22 -> v23 keeps variable and transfer sources verbatim.
                // v23 -> v24 keeps the implicit clamping integrator.
                // v24 -> v25 keeps every value caption visible.
                // v25 -> v26 reserves inf. Document::read renames a variable
                // called inf after parsing, because its uses are expressions.
                // v26 -> v27 keeps every clock reference on its own sheet.
                // v27 -> v28 merges multiply and divide. Document::read converts
                // the parsed parts together with every reference to their pins.
                // v28 -> v29 moves terminals of comparators and even sums.
                // Document::read returns the fixed routes on them to automatic
                // wiring once the parts are valid. Nothing else changes.
                // v29 -> v30 adds and, or and xor without changing existing blocks.
                // v30 -> v31 leaves legs absent, which keeps a phase-shift PWM
                // at two legs.
                // v31 -> v32 keeps the numbers of every fixed sampling clock.
                // v32 -> v33 leaves the forward voltage of every NMOS body diode
                // absent, which keeps the diode conducting from zero volts.
                // v33 -> v34 keeps both numeric intervals unchanged.
                // v34 -> v35 adds dcCurrent without changing existing parts.
                // v35 -> v36 drops simulation.integrationMethod below. Every
                // circuit now uses the method that was the default.
                // v36 -> v37 adds dedicated filters without reinterpreting any transfer functions.
                let next_version = (version + 1).to_string();
                next.splice(start..end, next_version.bytes());
                if version == 35 {
                    drop_integration_method(&mut next)?;
                }
                bytes = Cow::Owned(next);
            }
            _ => {
                return Err(Error::invalid(
                    "version",
                    format!(
                        "unsupported circuit version: {version} (supported: v{FIRST_READABLE_VERSION}–v{FILE_VERSION})"
                    ),
                ));
            }
        }
    }
}

/// The settings of a file before v36, which could choose the method.
#[derive(Deserialize)]
struct OldSettings<'a> {
    #[serde(
        borrow,
        default,
        rename = "integrationMethod",
        deserialize_with = "present"
    )]
    method: Option<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum OldMethod {
    BackwardEuler,
    Trapezoidal,
}

/// Cut the member with one of its commas and keep every other byte.
fn drop_integration_method(bytes: &mut Vec<u8>) -> Result<(), Error> {
    #[derive(Deserialize)]
    struct Sheet<'a> {
        #[serde(borrow)]
        simulation: Option<&'a RawValue>,
    }
    let sheet: Sheet<'_> = serde_json::from_slice(bytes).map_err(invalid_json)?;
    // The circuit parser rejects settings that are missing or not an object.
    let Some(settings) = sheet
        .simulation
        .map(RawValue::get)
        .filter(|text| text.starts_with('{'))
    else {
        return Ok(());
    };
    let old: OldSettings<'_> = serde_json::from_str(settings).map_err(invalid_json)?;
    let Some(method) = old.method.map(RawValue::get) else {
        return Ok(());
    };
    serde_json::from_str::<OldMethod>(method).map_err(|error| {
        Error::new(
            "invalidCircuit",
            format!("simulation.integrationMethod: {error}"),
        )
    })?;
    let value = method.as_ptr() as usize - settings.as_ptr() as usize;
    let end = value + method.len();
    let quote = settings[..value].rfind('"').expect("closing quote");
    let key = settings[..quote].rfind('"').expect("opening quote");
    let before = settings[..key].trim_end();
    let cut = if let Some(before) = before.strip_suffix(',') {
        before.len()..end
    } else {
        let after = settings[end..].trim_start();
        let after = after.strip_prefix(',').unwrap_or(after);
        key..settings.len() - after.len()
    };
    let offset = settings.as_ptr() as usize - bytes.as_ptr() as usize;
    bytes.drain(offset + cut.start..offset + cut.end);
    Ok(())
}

/// The multiply and divide blocks of one sheet as v27 stored them. v28 has one
/// block with an operator for each numbered input.
pub(super) struct OldProducts(BTreeMap<String, [&'static str; 2]>);

impl OldProducts {
    /// Convert the parts. Their terminals must then be renamed wherever the
    /// sheet refers to them.
    pub(super) fn merge<'a>(
        parts: impl Iterator<Item = (&'a String, &'a mut Part)>,
    ) -> Result<Self, Error> {
        let mut merged = BTreeMap::new();
        for (id, part) in parts {
            let (pins, inputs) = match part.kind.as_str() {
                kind if kind == PartKind::Multiply.as_str() => (["a", "b"], "**"),
                DIVIDE => (["num", "den"], "*/"),
                _ => continue,
            };
            // Neither block had parameters. Do not make an invalid file valid.
            if let Some(key) = part.parameters.keys().next() {
                return Err(Error::invalid(id, format!("unknown parameter: {key}")));
            }
            part.kind = PartKind::Multiply.into();
            part.parameters = input_list::product_parameters(inputs, "rectangular");
            merged.insert(id.clone(), pins);
        }
        Ok(Self(merged))
    }

    pub(super) fn rename(&self, terminal: &mut String) -> Result<(), Error> {
        let Some((id, pin)) = terminal.split_once('.') else {
            return Ok(());
        };
        let Some(&[first, second]) = self.0.get(id) else {
            return Ok(());
        };
        let number = if pin == first {
            1
        } else if pin == second {
            2
        } else if pin == "out" {
            return Ok(());
        } else {
            return Err(
                Error::invalid(terminal, "unknown terminal").with_candidates(
                    Candidates::Terminals {
                        valid_terminals: vec![first.into(), second.into(), "out".into()],
                    },
                ),
            );
        };
        *terminal = format!("{id}.in{number}");
        Ok(())
    }

    pub(super) fn rename_keys<T>(&self, map: &mut BTreeMap<String, T>) -> Result<(), Error> {
        *map = std::mem::take(map)
            .into_iter()
            .map(|(mut terminal, value)| {
                self.rename(&mut terminal)?;
                Ok((terminal, value))
            })
            .collect::<Result<_, Error>>()?;
        Ok(())
    }
}

impl Circuit {
    /// v27 -> v28 on the top-level sheet and every definition, used or not.
    pub(super) fn merge_products(&mut self) -> Result<(), Error> {
        merge_sheet(
            &mut self.parts,
            &mut self.nets,
            &mut self.bends,
            self.routes.values_mut().map(|route| &mut route.pins),
        )?;
        for (name, sheet) in &mut self.subcircuits {
            merge_sheet(
                &mut sheet.parts,
                &mut sheet.nets,
                &mut sheet.bends,
                sheet.routes.values_mut().map(|route| &mut route.pins),
            )
            .map_err(|error| in_definition(error, name))?;
        }
        Ok(())
    }
}

fn merge_sheet<'a>(
    parts: &mut BTreeMap<String, Part>,
    nets: &mut BTreeMap<String, Vec<String>>,
    bends: &mut Option<BTreeMap<String, Point>>,
    route_pins: impl Iterator<Item = &'a mut BTreeMap<String, usize>>,
) -> Result<(), Error> {
    let old = OldProducts::merge(parts.iter_mut())?;
    for terminal in nets.values_mut().flatten() {
        old.rename(terminal)?;
    }
    if let Some(bends) = bends {
        old.rename_keys(bends)?;
    }
    for pins in route_pins {
        old.rename_keys(pins)?;
    }
    Ok(())
}

/// Whether v29 moved this terminal: the output of a comparator, and the lower
/// inputs of a rectangular sum with an even number of slots.
fn terminal_moved(part: &Part, pin: &str) -> bool {
    let Some(kind) = part.kind.known() else {
        return false;
    };
    match kind {
        PartKind::Comparator => pin == "out",
        PartKind::Sum => InputList::read(kind, kind.as_str(), &part.parameters).is_ok_and(|list| {
            let index = pin.strip_prefix("in").and_then(|n| n.parse::<usize>().ok());
            let port = index.and_then(|n| list.ports().nth(n.checked_sub(1)?));
            list.splits_sum() && port.is_some_and(|(_, [_, row])| row > 0)
        }),
        _ => false,
    }
}

/// Whether a fixed route with these terminals ends where v29 moved one. It has
/// to end at its terminals, so it goes back to automatic wiring.
pub(super) fn ends_at_moved<'a>(
    mut terminals: impl Iterator<Item = &'a String>,
    part: impl Fn(&str) -> Option<&'a Part>,
) -> bool {
    terminals.any(|terminal| {
        let end = terminal.split_once('.');
        end.is_some_and(|(id, pin)| part(id).is_some_and(|part| terminal_moved(part, pin)))
    })
}

impl Circuit {
    /// v28 -> v29 on the top-level sheet and every definition, used or not.
    /// Nets name their terminals, so they and every placement stay as they are.
    pub(super) fn free_moved_terminals(&mut self) {
        let definitions = self.subcircuits.values_mut();
        let sheets = definitions.map(|definition| (&definition.parts, &mut definition.routes));
        for (parts, routes) in std::iter::once((&self.parts, &mut self.routes)).chain(sheets) {
            routes.retain(|_, tree| !ends_at_moved(tree.pins.keys(), |id| parts.get(id)));
        }
    }
}

impl Circuit {
    pub(super) fn reject_legacy_filters(&self) -> Result<(), Error> {
        let check = |parts: &BTreeMap<String, Part>| {
            for (id, part) in parts {
                if part.kind.known().is_some_and(PartKind::is_filter) {
                    return Err(Error::invalid(id, "This block requires circuit version 37")
                        .at("domain", format!("/parts/{id}/type")));
                }
            }
            Ok(())
        };
        check(&self.parts)?;
        for (name, sheet) in &self.subcircuits {
            check(&sheet.parts).map_err(|error| in_definition(error, name))?;
        }
        Ok(())
    }
}
