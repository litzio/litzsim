//! Clock references that cross a subcircuit boundary.
//!
//! A stored `pwm` value names a PWM on the same sheet (`PWM`), a PWM inside a
//! block of the sheet (`X2/PWM`), or, in a definition, one of its clock inputs
//! (`@sync`). A definition declares no inputs: the ones it needs are the
//! `@` names its parts use. Each block names a PWM for them in `clockInputs`.
use super::subcircuit::{Subcircuit, definition_path};
use super::variables::pointer_token;
use super::{
    Candidates, Circuit, ClockChoices, ClockMode, Error, Part, PartKind, SampleTiming,
    clock_mode_problem, identifier, variables,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const KEYS: [&str; 2] = ["soc", "sampleClock"];

/// The clock input a reference names, without its `@`.
pub(super) fn input_name(reference: &str) -> Option<&str> {
    reference.strip_prefix('@')
}

/// Whether a reference has an `@` without a valid clock input name after it.
fn malformed(reference: &str) -> bool {
    input_name(reference).is_some_and(|name| !identifier(name))
}

fn input_reference(name: &str) -> String {
    format!("@{name}")
}

/// The part of this sheet a reference starts at: a PWM or the block above it.
pub(super) fn head(reference: &str) -> Option<&str> {
    match input_name(reference) {
        Some(_) => None,
        None => reference.split('/').next(),
    }
}

/// Replace the part of this sheet a reference starts at.
pub(super) fn with_head(reference: &str, head: &str) -> String {
    match reference.split_once('/') {
        Some((_, below)) => format!("{head}/{below}"),
        None => head.to_owned(),
    }
}

fn kind_name(digital: bool) -> &'static str {
    if digital { "digital PWM" } else { "PWM" }
}

/// Whether a part is a digital PWM, if it can clock other parts at all.
fn clock_kind(part: &Part) -> Option<bool> {
    match part.kind.known() {
        Some(PartKind::DigitalPwm) => Some(true),
        Some(PartKind::Pwm | PartKind::DutyPwm) => Some(false),
        _ => None,
    }
}

fn is_block(part: &Part) -> bool {
    part.kind.known() == Some(PartKind::Subcircuit)
}

/// The file path of a block's clock input.
fn input_path(id: &str, input: &str) -> String {
    format!(
        "/parts/{}/clockInputs/{}",
        pointer_token(id),
        pointer_token(input)
    )
}

impl Part {
    /// Every PWM this part follows, as stored: its own clock or, for a block,
    /// the PWM of each clock input.
    pub(super) fn clock_references(&self) -> impl Iterator<Item = &str> {
        KEYS.iter()
            .filter_map(|key| self.parameters.get(*key)?.get("pwm")?.as_str())
            .chain(self.clock_inputs.values().map(String::as_str))
    }

    /// Replace the references for which `change` returns a new one.
    pub(super) fn change_clock_references(&mut self, change: impl Fn(&str) -> Option<String>) {
        for key in KEYS {
            if let Some(pwm) = self
                .parameters
                .get_mut(key)
                .and_then(|clock| clock.get_mut("pwm"))
                && let Some(new) = pwm.as_str().and_then(&change)
            {
                *pwm = new.into();
            }
        }
        for pwm in self.clock_inputs.values_mut() {
            if let Some(new) = change(pwm) {
                *pwm = new;
            }
        }
    }
}

/// Turn every PWM that `parts` follow outside themselves into a clock input,
/// one per PWM, and return what the block around them has to name for each.
/// An input of the enclosing definition keeps its name.
pub(super) fn take_outside(parts: &mut BTreeMap<String, Part>) -> BTreeMap<String, String> {
    let outside: BTreeSet<String> = parts
        .values()
        .flat_map(Part::clock_references)
        .filter(|reference| head(reference).is_none_or(|id| !parts.contains_key(id)))
        .map(str::to_owned)
        .collect();
    let mut inputs: BTreeMap<String, String> = outside
        .iter()
        .filter_map(|reference| Some((input_name(reference)?.to_owned(), reference.clone())))
        .collect();
    for reference in &outside {
        if input_name(reference).is_none() {
            let name = std::iter::once("sync".to_owned())
                .chain((2..).map(|n| format!("sync{n}")))
                .find(|name| !inputs.contains_key(name))
                .expect("available clock input name");
            inputs.insert(name, reference.clone());
        }
    }
    let names: BTreeMap<_, _> = inputs
        .iter()
        .map(|(name, reference)| (reference.clone(), input_reference(name)))
        .collect();
    for part in parts.values_mut() {
        part.change_clock_references(|reference| names.get(reference).cloned());
    }
    inputs
}

/// A clock input a definition needs, as its parts use it.
#[derive(Clone, Debug)]
pub(crate) struct ClockInput {
    pub(crate) digital: bool,
    /// Parts of the definition that follow this input, blocks included.
    pub(crate) consumers: Vec<String>,
    /// The first consumer that needs the other kind of PWM.
    conflict: Option<String>,
}

pub(crate) type ClockInputs = BTreeMap<String, ClockInput>;

#[derive(Debug, Serialize)]
pub struct ClockInputInfo {
    /// `pwm` for a PWM or duty PWM, `digitalPwm` for a digital PWM.
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub consumers: Vec<String>,
}

impl ClockInput {
    fn kind(&self) -> &'static str {
        if self.digital { "digitalPwm" } else { "pwm" }
    }

    pub(super) fn into_info(self) -> ClockInputInfo {
        ClockInputInfo {
            kind: self.kind(),
            consumers: self.consumers,
        }
    }
}

/// The inputs each definition needs, computed once per definition.
pub(super) struct InputIndex<'a> {
    definitions: &'a BTreeMap<String, Subcircuit>,
    known: BTreeMap<&'a str, ClockInputs>,
}

impl<'a> InputIndex<'a> {
    pub(super) fn new(definitions: &'a BTreeMap<String, Subcircuit>) -> Self {
        Self {
            definitions,
            known: BTreeMap::new(),
        }
    }

    pub(super) fn of(&mut self, name: &str) -> &ClockInputs {
        static NONE: ClockInputs = ClockInputs::new();
        let Some((name, definition)) = self.definitions.get_key_value(name) else {
            return &NONE;
        };
        if !self.known.contains_key(name.as_str()) {
            // A definition that contains itself is reported on its own.
            self.known.insert(name, ClockInputs::new());
            let inputs = self.on_sheet(&definition.parts);
            self.known.insert(name, inputs);
        }
        &self.known[name.as_str()]
    }

    fn on_sheet(&mut self, parts: &BTreeMap<String, Part>) -> ClockInputs {
        let mut inputs = ClockInputs::new();
        let mut need = |name: &str, digital: bool, consumer: &str| {
            let input = inputs.entry(name.to_owned()).or_insert(ClockInput {
                digital,
                consumers: Vec::new(),
                conflict: None,
            });
            if input.digital != digital {
                input.conflict.get_or_insert_with(|| consumer.to_owned());
            }
            if input.consumers.last().is_none_or(|last| last != consumer) {
                input.consumers.push(consumer.to_owned());
            }
        };
        for (id, part) in parts {
            if is_block(part) {
                for (key, reference) in &part.clock_inputs {
                    if let Some(name) = input_name(reference)
                        && let Some(inner) = part
                            .definition
                            .as_deref()
                            .and_then(|definition| self.of(definition).get(key))
                    {
                        need(name, inner.digital, id);
                    }
                }
            } else if let Ok(Some(timing)) = part.sample_timing(id)
                && let Some(name) = timing.pwm().and_then(input_name)
            {
                need(name, timing.digital(), id);
            }
        }
        inputs
    }
}

/// A PWM the parts of a sheet can follow.
pub(crate) struct ClockTarget {
    reference: String,
    digital: bool,
}

/// A clock input of a block and what the sheet lets it follow.
#[derive(Debug, Serialize)]
pub struct BlockClockInput<'a> {
    pub name: String,
    #[serde(flatten)]
    pub info: ClockInputInfo,
    /// The PWM this block follows now.
    pub reference: Option<&'a str>,
    pub references: Vec<String>,
}

impl Circuit {
    /// The part a reference to this sheet or below names. A flat circuit
    /// already uses the whole path as the part ID.
    fn clock_part(&self, reference: &str) -> Option<&Part> {
        if let Some(part) = self.parts.get(reference) {
            return Some(part);
        }
        let mut parts = &self.parts;
        let mut rest = reference;
        while let Some((id, below)) = rest.split_once('/') {
            let definition = parts.get(id)?.definition.as_deref()?;
            parts = &self.definitions().get(definition)?.parts;
            rest = below;
        }
        parts.get(rest)
    }

    /// PWMs of this sheet, then PWMs inside its blocks, then the enclosing
    /// definition's clock inputs.
    pub(crate) fn clock_targets(&self) -> Vec<ClockTarget> {
        let mut targets = Vec::new();
        let mut blocks = Vec::new();
        for (id, part) in &self.parts {
            if is_block(part) {
                blocks.push((id.clone(), part, Vec::new()));
            } else if let Some(digital) = clock_kind(part)
                && check_frequency(id, part).is_ok()
            {
                targets.push(ClockTarget {
                    reference: id.clone(),
                    digital,
                });
            }
        }
        while !blocks.is_empty() {
            for (path, block, around) in std::mem::take(&mut blocks) {
                let Some((name, definition)) = block
                    .definition
                    .as_ref()
                    .and_then(|name| self.definitions().get_key_value(name))
                else {
                    continue;
                };
                // An error in an unchecked file can also ask for candidates.
                if around.contains(&name) {
                    continue;
                }
                let around: Vec<_> = around.into_iter().chain([name]).collect();
                for (id, part) in &definition.parts {
                    let path = format!("{path}/{id}");
                    if is_block(part) {
                        blocks.push((path, part, around.clone()));
                    } else if let Some(digital) = clock_kind(part)
                        && check_frequency(&path, part).is_ok()
                    {
                        targets.push(ClockTarget {
                            reference: path,
                            digital,
                        });
                    }
                }
            }
        }
        if self.scope.is_some() {
            let inputs = InputIndex::new(self.definitions()).on_sheet(&self.parts);
            targets.extend(inputs.into_iter().map(|(name, input)| ClockTarget {
                reference: input_reference(&name),
                digital: input.digital,
            }));
        }
        targets
    }

    /// List every PWM the sheet can follow, digital or not.
    pub(super) fn with_clock_candidates(&self, error: Error) -> Error {
        let targets = self.clock_targets();
        error.with_candidates(Candidates::ClockTargets {
            valid_clock_targets: targets.into_iter().map(|target| target.reference).collect(),
        })
    }

    fn target_candidates(&self, digital: bool) -> Candidates {
        Candidates::ClockTargets {
            valid_clock_targets: references(&self.clock_targets(), digital),
        }
    }

    /// The clock modes `id` accepts, and for each referring mode the PWMs it
    /// may follow. A mode without a candidate is left out.
    pub(crate) fn clock_choices(&self, id: &str, targets: &[ClockTarget]) -> Option<ClockChoices> {
        let part = self.parts.get(id)?;
        let key = part.clock_key()?;
        let modes = SampleTiming::MODES
            .into_iter()
            .filter(|(mode, _)| clock_mode_problem(&part.kind, mode).is_none())
            .filter_map(|(mode, digital)| {
                let references = digital.map(|digital| references(targets, digital));
                references
                    .as_ref()
                    .is_none_or(|parts| !parts.is_empty())
                    .then_some(ClockMode { mode, references })
            })
            .collect();
        Some(ClockChoices {
            key,
            required: part.kind.known() == Some(PartKind::Sampler),
            modes,
        })
    }

    /// The clock inputs of block `id` with the PWMs the sheet offers them.
    pub(crate) fn block_clock_inputs(
        &self,
        id: &str,
        targets: &[ClockTarget],
    ) -> Vec<BlockClockInput<'_>> {
        let Some((part, name)) = self
            .parts
            .get(id)
            .and_then(|part| Some((part, part.definition.as_deref()?)))
        else {
            return Vec::new();
        };
        InputIndex::new(self.definitions())
            .of(name)
            .iter()
            .map(|(name, input)| BlockClockInput {
                name: name.clone(),
                info: input.clone().into_info(),
                reference: part.clock_inputs.get(name).map(String::as_str),
                references: references(targets, input.digital),
            })
            .collect()
    }

    /// Check that `reference` names a PWM of the right kind for `target`.
    pub(super) fn validate_pwm(
        &self,
        target: &str,
        reference: &str,
        digital: bool,
    ) -> Result<(), Error> {
        if let Some(input) = input_name(reference) {
            let (reason, message) = if !identifier(input) {
                (
                    "clockInputName",
                    format!("{reference} is not a clock input name"),
                )
            } else if self.scope.is_none() {
                (
                    "clockInputOutsideDefinition",
                    format!(
                        "{reference} names a clock input, which only a subcircuit definition has"
                    ),
                )
            } else {
                return Ok(());
            };
            return Err(clock_error(target, reason, message)
                .related([reference])
                .with_candidates(self.target_candidates(digital)));
        }
        let part = self.clock_part(reference);
        if part.and_then(clock_kind) != Some(digital) {
            return Err(clock_error(
                target,
                if part.is_some() {
                    "clockTargetKind"
                } else {
                    "clockTargetMissing"
                },
                format!("{reference} must identify a {}", kind_name(digital)),
            )
            .related([reference])
            .with_candidates(self.target_candidates(digital)));
        }
        check_frequency(reference, part.expect("checked PWM"))
    }

    pub(in crate::circuit) fn validate_part_clock(
        &self,
        id: &str,
        part: &Part,
    ) -> Result<(), Error> {
        if let Some(clock) = part.sample_timing(id)?
            && let Some(pwm) = clock.pwm()
        {
            self.validate_pwm(id, pwm, clock.digital())?;
        }
        Ok(())
    }

    /// Check that every block names a PWM for each clock input its definition
    /// needs, and no other. At the top level this covers the whole file, so
    /// one report lists every block that still needs the same input.
    pub(super) fn validate_clock_inputs(&self) -> Result<(), Error> {
        let definitions = self.definitions();
        let mut index = InputIndex::new(definitions);
        if self.scope.is_some() {
            for (name, input) in index.on_sheet(&self.parts) {
                if let Some(conflict) = &input.conflict {
                    return Err(clock_error(
                        conflict,
                        "clockInputKind",
                        format!(
                            "Clock input @{name} cannot serve both {conflict} and {}: one needs a digital PWM and the other a PWM",
                            input.consumers[0]
                        ),
                    )
                    .related([input.consumers[0].as_str()]));
                }
            }
            return self.validate_block_inputs(&mut index);
        }
        // A malformed name is wrong where it is written. Do not ask the blocks
        // around that definition to supply it.
        for (name, definition) in definitions {
            let mut references = definition.parts.values().flat_map(Part::clock_references);
            if references.any(malformed) {
                self.body(name)?
                    .validate_input_names(&mut index)
                    .map_err(|error| super::subcircuit::in_definition(error, name))?;
            }
        }
        let mut missing: Option<(Error, String, String)> = None;
        for (prefix, id, part) in self.file_blocks() {
            let name = part.definition.as_deref().expect("block definition");
            for (input, need) in index.of(name) {
                if part.clock_inputs.contains_key(input) {
                    continue;
                }
                let (error, first, first_input) = missing.get_or_insert_with(|| {
                    let sheet = prefix.is_empty().then_some(self);
                    let error = missing_input(sheet, id, name, input, need).at(
                        "missingClockInput",
                        format!("{prefix}{}", input_path(id, input)),
                    );
                    (error, name.to_owned(), input.clone())
                });
                if first == name && first_input == input {
                    error
                        .uses
                        .push(format!("{prefix}/parts/{}", pointer_token(id)));
                }
            }
        }
        if let Some((error, ..)) = missing {
            return Err(error);
        }
        self.validate_block_inputs(&mut index)
    }

    fn validate_input_names(&self, index: &mut InputIndex<'_>) -> Result<(), Error> {
        for (id, part) in &self.parts {
            if let Some(name) = part.definition.as_deref() {
                let inputs = index.of(name);
                for (input, reference) in &part.clock_inputs {
                    if malformed(reference) {
                        self.validate_block_input(id, name, inputs, input, reference)?;
                    }
                }
            } else if part.clock_references().any(malformed) {
                self.validate_part_clock(id, part)?;
            }
        }
        Ok(())
    }

    fn validate_block_inputs(&self, index: &mut InputIndex<'_>) -> Result<(), Error> {
        for (id, part) in self.parts.iter().filter(|(_, part)| is_block(part)) {
            let Some(name) = part.definition.as_deref() else {
                continue;
            };
            let inputs = index.of(name);
            if let Some((input, need)) = inputs
                .iter()
                .find(|(input, _)| !part.clock_inputs.contains_key(*input))
            {
                let mut error = missing_input(Some(self), id, name, input, need)
                    .at("missingClockInput", input_path(id, input));
                error.uses = vec![format!("/parts/{}", pointer_token(id))];
                return Err(error);
            }
            for (input, reference) in &part.clock_inputs {
                self.validate_block_input(id, name, inputs, input, reference)?;
            }
        }
        Ok(())
    }

    fn validate_block_input(
        &self,
        id: &str,
        definition: &str,
        inputs: &ClockInputs,
        input: &str,
        reference: &str,
    ) -> Result<(), Error> {
        let path = input_path(id, input);
        let Some(need) = inputs.get(input) else {
            return Err(unknown_input(id, definition, inputs, input).at("unknownClockInput", path));
        };
        self.validate_pwm(id, reference, need.digital)
            .map_err(|mut error| {
                error.path.get_or_insert(path);
                error
            })
    }

    /// Every block of the file with the path of the sheet that holds it.
    fn file_blocks(&self) -> impl Iterator<Item = (String, &str, &Part)> {
        std::iter::once((String::new(), &self.parts))
            .chain(
                self.subcircuits
                    .iter()
                    .map(|(name, definition)| (definition_path(name), &definition.parts)),
            )
            .flat_map(|(prefix, parts)| {
                parts
                    .iter()
                    .filter(|(_, part)| is_block(part) && part.definition.is_some())
                    .map(move |(id, part)| (prefix.clone(), id.as_str(), part))
            })
    }

    /// Parts of this sheet that follow PWM `id` or one inside block `id`.
    pub(super) fn clock_users(&self, id: &str) -> Vec<&str> {
        self.parts
            .iter()
            .filter(|(user, part)| {
                *user != id
                    && part
                        .clock_references()
                        .any(|reference| head(reference) == Some(id))
            })
            .map(|(user, _)| user.as_str())
            .collect()
    }

    /// Refuse to remove a PWM, or the block above it, while `users` follow it.
    pub(super) fn clock_in_use(id: &str, users: &[&str]) -> Error {
        let mut error = clock_error(
            id,
            "clockInUse",
            format!("PWM is referenced by {}", users.join(", ")),
        )
        .related(users.iter().copied());
        error.uses = users
            .iter()
            .map(|user| format!("/parts/{}", pointer_token(user)))
            .collect();
        error
    }

    pub(super) fn set_clock_input(
        &mut self,
        id: &str,
        input: &str,
        pwm: Option<&str>,
    ) -> Result<(), Error> {
        let part = self.require_part(id)?;
        let Some(name) = part.definition.as_deref() else {
            return Err(Error::invalid(id, "Expected a subcircuit block"));
        };
        let Some(reference) = pwm else {
            if !part.clock_inputs.contains_key(input) {
                let mut index = InputIndex::new(self.definitions());
                return Err(unknown_input(id, name, index.of(name), input)
                    .at("unknownClockInput", input_path(id, input)));
            }
            self.parts
                .get_mut(id)
                .expect("required block")
                .clock_inputs
                .remove(input);
            return Ok(());
        };
        let mut index = InputIndex::new(self.definitions());
        self.validate_block_input(id, name, index.of(name), input, reference)?;
        self.parts
            .get_mut(id)
            .expect("required block")
            .clock_inputs
            .insert(input.to_owned(), reference.to_owned());
        Ok(())
    }

    /// Set clock input `input` on blocks anywhere in the file, by file path.
    pub(super) fn assign_clock_input(
        &mut self,
        input: &str,
        blocks: &BTreeMap<String, String>,
    ) -> Result<(), Error> {
        for (path, pwm) in blocks {
            let unknown = || {
                Error::invalid(
                    path,
                    format!(
                        "{path} is not a block path such as /parts/X1 or /subcircuits/NAME/parts/X1"
                    ),
                )
            };
            let (sheet, id) = path.rsplit_once("/parts/").ok_or_else(unknown)?;
            if sheet.is_empty() {
                self.set_clock_input(id, input, Some(pwm))?;
                continue;
            }
            let name = sheet.strip_prefix("/subcircuits/").ok_or_else(unknown)?;
            let mut body = self.body(name).map_err(|_| unknown())?;
            body.set_clock_input(id, input, Some(pwm))
                .map_err(|error| super::subcircuit::in_definition(error, name))?;
            self.store_body(name, body);
        }
        Ok(())
    }

    /// Rename clock input `name` of this definition where its parts use it.
    pub(super) fn rename_clock_input(&mut self, name: &str, new_name: &str) -> Result<(), Error> {
        if self.scope.is_none() {
            return Err(clock_error(
                name,
                "clockInputOutsideDefinition",
                "Rename a clock input inside its definition with --in".into(),
            ));
        }
        let inputs = InputIndex::new(self.definitions()).on_sheet(&self.parts);
        if !inputs.contains_key(name) {
            let definition = &self.scope.as_ref().expect("definition scope").name;
            let mut error = unknown_input(name, definition, &inputs, name);
            error.reason = Some("unknownClockInput");
            return Err(error);
        }
        if !identifier(new_name) || inputs.contains_key(new_name) {
            return Err(clock_error(
                name,
                "clockInputName",
                format!("Expected an unused clock input name, got {new_name}"),
            ));
        }
        for part in self.parts.values_mut() {
            part.change_clock_references(|reference| {
                (input_name(reference) == Some(name)).then(|| input_reference(new_name))
            });
        }
        Ok(())
    }

    fn change_blocks(&mut self, definition: &str, mut change: impl FnMut(&mut Part)) {
        self.parts
            .values_mut()
            .chain(
                self.subcircuits
                    .values_mut()
                    .flat_map(|definition| definition.parts.values_mut()),
            )
            .filter(|part| part.definition.as_deref() == Some(definition))
            .for_each(&mut change);
    }

    /// Follow a renamed clock input of `definition` on every block that uses it.
    pub(super) fn rename_block_inputs(&mut self, definition: &str, old: &str, new: &str) {
        self.change_blocks(definition, |part| {
            if let Some(reference) = part.clock_inputs.remove(old) {
                part.clock_inputs.insert(new.to_owned(), reference);
            }
        });
    }

    pub(super) fn needed_clock_inputs(&self, definition: &str) -> BTreeSet<String> {
        InputIndex::new(self.definitions())
            .of(definition)
            .keys()
            .cloned()
            .collect()
    }

    /// Drop clock inputs of `definition` that an edit left without a consumer
    /// from the blocks that use it, then the same in the definitions around them.
    pub(super) fn drop_unused_inputs(&mut self, definition: &str, before: &BTreeSet<String>) {
        let mut pending = vec![(definition.to_owned(), before.clone())];
        while let Some((name, before)) = pending.pop() {
            let needed = self.needed_clock_inputs(&name);
            let unused: Vec<_> = before.difference(&needed).cloned().collect();
            if unused.is_empty() {
                continue;
            }
            // What the dropped inputs passed on may have been the last use of
            // an input of the sheet around the block.
            let drop = |parts: &mut BTreeMap<String, Part>| {
                let mut passed = BTreeSet::new();
                for part in parts.values_mut() {
                    if part.definition.as_ref() == Some(&name) {
                        for input in &unused {
                            let reference = part.clock_inputs.remove(input);
                            passed.extend(
                                reference.as_deref().and_then(input_name).map(str::to_owned),
                            );
                        }
                    }
                }
                passed
            };
            drop(&mut self.parts);
            for (owner, sheet) in &mut self.subcircuits {
                pending.push((owner.clone(), drop(&mut sheet.parts)));
            }
        }
    }

    /// Follow parts that moved inside `definition`: every reference from
    /// another sheet that passes through it gets the part's new place.
    /// `before` still holds the file from before the edit, `moved` maps each
    /// surviving old part ID to its place, and `deleted` maps each missing one
    /// to the ID its deletion named.
    pub(super) fn follow_clock_paths(
        &mut self,
        before: &Self,
        definition: &str,
        moved: &BTreeMap<String, String>,
        deleted: &BTreeMap<String, String>,
    ) -> Result<(), Error> {
        let mut lost = BTreeMap::<String, Vec<(String, String)>>::new();
        let mut follow = |prefix: &str, parts: &mut BTreeMap<String, Part>| {
            let sheet = parts.clone();
            for (user, part) in parts {
                let removed = std::cell::RefCell::new(Vec::new());
                part.change_clock_references(|reference| {
                    let mut place = Vec::new();
                    let mut sheet = Some(&sheet);
                    let mut inside = false;
                    let mut changed = false;
                    for id in reference.split('/') {
                        match moved.get(id) {
                            _ if !inside => place.push(id),
                            Some(new) => {
                                changed |= new != id;
                                place.push(new);
                            }
                            None => {
                                removed.borrow_mut().push(id.to_owned());
                                return None;
                            }
                        }
                        let next = sheet
                            .and_then(|parts| parts.get(id))
                            .and_then(|part| part.definition.as_deref());
                        inside = next == Some(definition);
                        sheet = next
                            .and_then(|name| before.definitions().get(name))
                            .map(|definition| &definition.parts);
                    }
                    changed.then(|| place.join("/"))
                });
                for id in removed.into_inner() {
                    let id = deleted.get(&id).cloned().unwrap_or(id);
                    lost.entry(id).or_default().push((
                        user.clone(),
                        format!("{prefix}/parts/{}", pointer_token(user)),
                    ));
                }
            }
        };
        follow("", &mut self.parts);
        for (name, sheet) in &mut self.subcircuits {
            if name != definition && before.definitions().contains_key(name) {
                follow(&definition_path(name), &mut sheet.parts);
            }
        }
        let Some((id, users)) = lost.into_iter().next() else {
            return Ok(());
        };
        let names: Vec<_> = users.iter().map(|(user, _)| user.as_str()).collect();
        let mut error = Self::clock_in_use(&id, &names);
        error.uses = users.into_iter().map(|(_, path)| path).collect();
        Err(error)
    }
}

fn references(targets: &[ClockTarget], digital: bool) -> Vec<String> {
    targets
        .iter()
        .filter(|target| target.digital == digital)
        .map(|target| target.reference.clone())
        .collect()
}

fn clock_error(target: &str, reason: &'static str, message: String) -> Error {
    let mut error = Error::invalid(target, message);
    error.reason = Some(reason);
    error
}

fn missing_input(
    sheet: Option<&Circuit>,
    id: &str,
    definition: &str,
    input: &str,
    need: &ClockInput,
) -> Error {
    let consumers = need.consumers.join(", ");
    let error = Error::invalid(
        id,
        format!(
            "{id} needs a {} for clock input {input} of {definition}, used by {consumers}",
            kind_name(need.digital)
        ),
    )
    .related(need.consumers.iter().map(String::as_str));
    match sheet {
        Some(sheet) => error.with_candidates(sheet.target_candidates(need.digital)),
        None => error,
    }
}

fn unknown_input(id: &str, definition: &str, inputs: &ClockInputs, input: &str) -> Error {
    let known: Vec<_> = inputs.keys().map(String::as_str).collect();
    Error::invalid(
        id,
        format!(
            "{definition} has no clock input {input} (clock inputs: {})",
            if known.is_empty() {
                "none".into()
            } else {
                known.join(", ")
            }
        ),
    )
    .related([input])
}

fn check_frequency(pwm: &str, part: &Part) -> Result<(), Error> {
    let frequency = part.parameters.get("frequency_Hz");
    // Editing can reference an unresolved PWM. Final validation checks its
    // frequency on the numeric projection of the whole circuit.
    if frequency.is_some_and(Value::is_string) {
        return Ok(());
    }
    let frequency = frequency.and_then(Value::as_f64).unwrap_or(0.0);
    if frequency <= 0.0 || !(1.0 / frequency).is_finite() || 1.0 / frequency == 0.0 {
        let error = Error::invalid(
            pwm,
            format!("{pwm} must have a positive, finite PWM frequency and period"),
        );
        return Err(if pwm.contains('/') {
            error
        } else {
            error.at("domain", variables::parameter_path(pwm, "frequency_Hz"))
        });
    }
    Ok(())
}
