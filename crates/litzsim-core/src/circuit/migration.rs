use super::{Error, FILE_VERSION};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::borrow::Cow;

const FIRST_READABLE_VERSION: i32 = 17;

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
            17..=26 => {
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
                let next_version = (version + 1).to_string();
                next.splice(start..end, next_version.bytes());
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
