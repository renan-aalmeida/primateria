// Thin `#[wasm_bindgen]` shim: validates the target name and formats errors.
// All conversion logic lives in `convert`.

use wasm_bindgen::prelude::*;

use crate::convert::{convert_bytes, error_code, format_names, probe_bytes};

/// Converts `input` to the format named by `to`. `quality` (a whole number
/// 1-100) and `background` (hex `"RRGGBB"`) may be `undefined` for the encoder
/// defaults. `from` names the source format and skips probing; `undefined`
/// probes the input.
///
/// Unknown target names throw `Error: midas:unknown_format: unknown target format "..."`,
/// and unknown source names `... unknown source format "..."`;
/// invalid options throw `Error: midas:invalid_option: <display>`; data errors
/// throw `Error: midas:<code>: <display>`.
#[wasm_bindgen]
pub fn convert(
    input: &[u8],
    to: &str,
    quality: Option<f64>,
    background: Option<String>,
    from: Option<String>,
) -> Result<Vec<u8>, JsError> {
    if midas::FormatId::from_name(to).is_none() {
        return Err(JsError::new(&format!(
            "midas:unknown_format: unknown target format {to:?}"
        )));
    }
    if let Some(from) = from
        .as_deref()
        .filter(|name| midas::FormatId::from_name(name).is_none())
    {
        return Err(JsError::new(&format!(
            "midas:unknown_format: unknown source format {from:?}"
        )));
    }
    convert_bytes(input, to, quality, background.as_deref(), from.as_deref())
        .map_err(|err| JsError::new(&format!("midas:{}: {err}", error_code(&err))))
}

/// Returns the canonical name of the probed format, or `undefined` if nothing matches.
#[wasm_bindgen]
pub fn probe(input: &[u8]) -> Option<String> {
    probe_bytes(input).map(str::to_owned)
}

/// Returns the canonical names of every format compiled into this build.
#[wasm_bindgen]
pub fn formats() -> Vec<String> {
    format_names().into_iter().map(str::to_owned).collect()
}
