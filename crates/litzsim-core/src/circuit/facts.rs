pub(super) mod flow;
mod origin;
mod targets;
pub use targets::Target;
pub(super) mod reach;
pub(crate) mod timing;
pub(super) use origin::{OriginIndex, split_id};

use super::{Connections, Document, Error, connections::ElectricalNodes};
use reach::{Links, links};
use std::borrow::Cow;

/// Build the lookup and the execution circuit from the same source. A borrowed
/// flat document may still contain expressions, so only expose its numeric view.
pub(super) struct AnalysisView<'a> {
    pub origins: OriginIndex<'a>,
    flat: Cow<'a, Document>,
}

impl<'a> AnalysisView<'a> {
    pub fn new(source: &'a Document) -> Result<Self, Error> {
        let flat = source.flatten()?;
        Ok(Self {
            origins: OriginIndex::new(source),
            flat,
        })
    }

    pub fn numeric(&self) -> &Document {
        self.flat.numeric()
    }
}

/// Connections, resolved electrical nodes and signal paths for one numeric view.
pub(super) struct Network<'a> {
    pub numeric: &'a Document,
    pub nets: Connections<'a>,
    pub nodes: ElectricalNodes<'a>,
    pub links: Links<'a>,
    pub origins: &'a OriginIndex<'a>,
}

impl<'a> Network<'a> {
    pub fn new(view: &'a AnalysisView<'_>) -> Result<Self, Error> {
        Self::with_connections(view, view.numeric().circuit().connections())
    }

    pub fn with_connections(
        view: &'a AnalysisView<'_>,
        nets: Connections<'a>,
    ) -> Result<Self, Error> {
        let numeric = view.numeric();
        let circuit = numeric.circuit();
        let nodes = nets.electrical_nodes(circuit);
        Ok(Self {
            numeric,
            links: links(circuit, &nets, &nodes)?,
            nets,
            nodes,
            origins: &view.origins,
        })
    }
}
