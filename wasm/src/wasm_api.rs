// Thin `#[wasm_bindgen]` shim: validates the target name and formats errors.
// All conversion logic lives in `convert`.

use wasm_bindgen::prelude::*;

use crate::convert::{convert_bytes, error_code, format_names, probe_bytes, target_names};

#[wasm_bindgen(typescript_custom_section)]
const CONVERT_OPTIONS: &str = r#"
/** What `convert` takes besides the file and the target. All of it is optional. */
export interface ConvertOptions {
  /** A whole number, 1-100, for the lossy formats. */
  quality?: number;
  /** What transparent pixels are laid on when the target has none, as hex `"RRGGBB"`. */
  background?: string;
  /** The source format. Give it for text formats, which cannot be told apart for certain from the bytes. */
  from?: string;
  /** When a document becomes a spreadsheet or other data, leave out what is not in its tables. Without it, such a document is refused. */
  tables?: boolean;
}
"#;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "ConvertOptions")]
    pub type ConvertOptions;
    #[wasm_bindgen(method, getter)]
    fn quality(this: &ConvertOptions) -> Option<f64>;
    #[wasm_bindgen(method, getter)]
    fn background(this: &ConvertOptions) -> JsValue;
    #[wasm_bindgen(method, getter)]
    fn from(this: &ConvertOptions) -> JsValue;
    #[wasm_bindgen(method, getter)]
    fn tables(this: &ConvertOptions) -> JsValue;
}

/// A getter typed `Option<String>` reads out of bounds when JS holds a number there.
fn string_option(name: &str, value: JsValue) -> Result<Option<String>, JsError> {
    if value.is_undefined() || value.is_null() {
        return Ok(None);
    }
    value.as_string().map(Some).ok_or_else(|| {
        JsError::new(&format!(
            "primateria:invalid_option: invalid option: {name} must be a string"
        ))
    })
}

/// `false` for an option left out, as `undefined` or `null`.
fn bool_option(name: &str, value: JsValue) -> Result<bool, JsError> {
    if value.is_undefined() || value.is_null() {
        return Ok(false);
    }
    value.as_bool().ok_or_else(|| {
        JsError::new(&format!(
            "primateria:invalid_option: invalid option: {name} must be a boolean"
        ))
    })
}

/// Converts `input` to the format named by `to`. Without `from` in the options,
/// the source format is detected from the bytes.
///
/// Unknown format names throw `Error: primateria:unknown_format: <which>`, invalid
/// options `Error: primateria:invalid_option: <why>`, and a file that cannot be
/// converted `Error: primateria:<code>: <why>`.
#[wasm_bindgen]
pub fn convert(
    input: &[u8],
    to: &str,
    options: Option<ConvertOptions>,
) -> Result<Vec<u8>, JsError> {
    let (quality, background, from, tables) = match options {
        Some(options) => (
            options.quality(),
            string_option("background", options.background())?,
            string_option("from", options.from())?,
            bool_option("tables", options.tables())?,
        ),
        None => (None, None, None, false),
    };
    if primateria::FormatId::from_name(to).is_none() {
        return Err(JsError::new(&format!(
            "primateria:unknown_format: unknown target format {to:?}"
        )));
    }
    if let Some(from) = from
        .as_deref()
        .filter(|name| primateria::FormatId::from_name(name).is_none())
    {
        return Err(JsError::new(&format!(
            "primateria:unknown_format: unknown source format {from:?}"
        )));
    }
    let (background, from) = (background.as_deref(), from.as_deref());
    convert_bytes(input, to, quality, background, from, tables)
        .map_err(|err| JsError::new(&format!("primateria:{}: {err}", error_code(&err))))
}

/// Returns the canonical name of the probed format, or `undefined` if nothing matches.
/// `hint`, a format name or file extension such as `"md"`, decides between text formats.
#[wasm_bindgen]
pub fn probe(input: &[u8], hint: Option<String>) -> Option<String> {
    probe_bytes(input, hint.as_deref()).map(str::to_owned)
}

/// Returns the canonical names of the formats that a file of format `from` converts to.
/// Empty for an unknown name.
#[wasm_bindgen]
pub fn targets(from: &str) -> Vec<String> {
    target_names(from).into_iter().map(str::to_owned).collect()
}

/// Returns the canonical names of every format compiled into this build.
#[wasm_bindgen]
pub fn formats() -> Vec<String> {
    format_names().into_iter().map(str::to_owned).collect()
}
