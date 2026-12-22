//! Resolve expanded part IDs against the authored instance tree. A copy may
//! already contain a newly inserted part, but its enclosing scopes must match.
use crate::circuit::{Circuit, Document, Error, InstanceInfo, Part};
use std::collections::BTreeMap;

pub(in crate::circuit) fn split_id(id: &str) -> (&str, &str) {
    id.rsplit_once('/').unwrap_or(("", id))
}

pub(in crate::circuit) struct OriginIndex<'a> {
    pub source: &'a Document,
    instances: BTreeMap<String, InstanceInfo<'a>>,
}

pub(in crate::circuit) struct Origin<'a> {
    pub scope: &'a str,
    pub local: &'a str,
    pub instance: Option<&'a InstanceInfo<'a>>,
}

impl<'a> OriginIndex<'a> {
    pub fn new(source: &'a Document) -> Self {
        Self {
            source,
            instances: source.instance_info(),
        }
    }

    pub fn locate<'b>(&'b self, id: &'b str) -> Origin<'b> {
        let (scope, local) = split_id(id);
        Origin {
            scope,
            local,
            instance: (!scope.is_empty()).then(|| &self.instances[scope]),
        }
    }

    pub fn shared(&self, definition: &str) -> bool {
        self.instances
            .values()
            .filter(|i| i.definition == definition)
            .nth(1)
            .is_some()
    }

    /// How the sheet of block `scope` names the PWM with path ID `pwm`: from
    /// this sheet down, or by a clock input that already follows it.
    pub fn clock_reference(&self, scope: &str, pwm: &str) -> Option<String> {
        if scope.is_empty() {
            return Some(pwm.to_owned());
        }
        if let Some(below) = pwm.strip_prefix(scope).and_then(|p| p.strip_prefix('/')) {
            return Some(below.to_owned());
        }
        self.instances[scope]
            .clock_inputs
            .iter()
            .find(|(_, followed)| *followed == pwm)
            .map(|(input, _)| format!("@{input}"))
    }

    pub fn part(&self, origin: &Origin<'_>) -> &'a Part {
        let parts = match origin.instance {
            Some(i) => &self.source.0.definitions()[i.definition].parts,
            None => &self.source.0.parts,
        };
        &parts[origin.local]
    }

    pub fn part_mut<'b>(&self, copy: &'b mut Circuit, id: &str) -> &'b mut Part {
        let origin = self.locate(id);
        let parts = match origin.instance {
            Some(i) => &mut copy.subcircuits.get_mut(i.definition).unwrap().parts,
            None => &mut copy.parts,
        };
        parts.get_mut(origin.local).unwrap()
    }
}

impl Origin<'_> {
    pub fn edit<T>(
        &self,
        copy: &mut Circuit,
        insert: impl FnOnce(&mut Circuit, &str) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let Some(info) = self.instance else {
            return insert(copy, self.local);
        };
        let mut body = copy.body(info.definition)?;
        let result = insert(&mut body, self.local)?;
        copy.store_body(info.definition, body);
        Ok(result)
    }
}
