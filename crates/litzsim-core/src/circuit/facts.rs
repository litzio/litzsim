pub(super) mod flow;
mod origin;
pub(super) mod reach;
pub(crate) mod timing;
pub(super) use origin::{OriginIndex, split_id};

use super::{Document, Error};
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
