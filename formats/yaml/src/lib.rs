#![deny(unsafe_code)]
//! Primateria YAML data (a safe subset) format crate: decode one YAML 1.2
//! document into a `Value`, and encode a `Value` as block-style YAML.
//!
//! Decoding reads:
//! - block mappings and sequences, a sequence also at its key's own
//!   indentation (`key:\n- a`); flow `{}` and `[]`, nested, with `[k: v]`
//!   single-pair maps;
//! - plain, single-quoted and double-quoted scalars (every escape, `\u`
//!   surrogate pairs as in JSON), folded across lines; `|` and `>` block
//!   scalars with chomping (`-`, `+`) and indentation indicators;
//! - comments, a leading `---` and a trailing `...`; a UTF-8 BOM, and
//!   UTF-16 input with its BOM;
//! - anchors and aliases, expanded by copying;
//! - plain scalars by the core schema: null (`null`, `~`, empty), bool
//!   (`true`, `false`), int (decimal, `0o`, `0x`), float (`.inf`, `.nan`,
//!   decimals with a fraction or an exponent), else string. `yes`, `no`,
//!   `on` and `off` are strings. Quoted scalars are strings.
//! - keys as strings of their source text after unquoting (`1: a` has the
//!   key `"1"`); `<<` is an ordinary key, not a merge.
//!
//! Errors:
//! - `UnsupportedFeature`: `"yaml: tags"`, `"yaml: complex keys"` (`? `, a
//!   flow collection or an alias as a key), `"yaml: multiple documents"`,
//!   `"yaml: directives"`;
//! - `Corrupt`: malformed input, a duplicate key, tabs in indentation,
//!   invalid UTF-8 or UTF-16, control characters, an unknown alias;
//! - `WouldLoseData`: an int outside i64, a decimal float that overflows;
//! - `LimitExceeded("data depth" | "data nodes")`: an alias counts its full
//!   size before it is copied, and an anchor's stored copy counts too;
//! - `LimitExceeded("yaml: repeated text")`: the text of those copies totals
//!   over `max_input_bytes`.
//!
//! Encoding writes block style with 2-space indentation. A sequence under a
//! key is indented by 2; a map in a sequence starts on the dash line. Empty
//! collections are `{}` and `[]`, floats use Python `repr` style plus `.inf`,
//! `-.inf` and `.nan`, and a `DateTime` is a string. A string is plain unless
//! it would read back as another type (YAML 1.1 bools included) or is unsafe
//! plain; then it is double-quoted with escapes.

mod decoder;
mod encoder;
mod probe;
mod schema;

pub use decoder::YamlDecoder;
pub use encoder::YamlEncoder;
pub use probe::YamlProbe;
