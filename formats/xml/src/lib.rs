#![deny(unsafe_code)]
//! Primateria XML data format crate: decode and encode well-formed XML 1.0 as
//! `Value`, by the Primateria XML convention below.
//!
//! # Decoding
//!
//! A non-validating XML 1.0 parser that never reads anything external:
//! - UTF-8, or UTF-16 with a BOM. A UTF-8 BOM is skipped. An XML declaration
//!   naming another encoding (UTF-16 is allowed only after a UTF-16 BOM) is
//!   `UnsupportedFeature("xml: non-UTF-8 encoding")`; a version other than
//!   1.0 is `UnsupportedFeature("xml: version other than 1.0")`.
//! - Any `<!DOCTYPE` is `UnsupportedFeature("xml: DOCTYPE")`. Without a DTD
//!   there are no external entities (XXE) and no entity expansion (billion
//!   laughs).
//! - References are the five predefined entities and character references;
//!   any other entity is `Corrupt`.
//! - Comments and processing instructions are skipped. CDATA is text.
//! - Namespaces are not resolved: `svg:rect` stays `svg:rect`, and `xmlns`
//!   and `xmlns:p` are ordinary attributes.
//! - Line endings become LF (XML 1.0 §2.11), and attribute values are
//!   normalized as CDATA attributes (§3.3.3): a literal tab or newline is a
//!   space, a character reference is kept.
//!
//! # The Primateria XML convention
//!
//! - The document is `Map[(root name, root content)]`.
//! - An element with no attributes and no child elements is a `String` of
//!   its text, as it is. An empty element is `""`.
//! - Any other element is a `Map` of:
//!   1. `"@name": String` per attribute, in document order;
//!   2. one entry per child element name, in order of first appearance: the
//!      child's content when the name appears once, else an `Array` of the
//!      contents in document order;
//!   3. `"#text": String` last, when there is text. Text segments between
//!      child elements that are whitespace only are dropped and the rest are
//!      concatenated. When the element has child elements the result is
//!      trimmed. Whitespace here is XML's: space, tab, LF, CR.
//!
//! Mixed content keeps its text but not where the text sat between the
//! children: `<p>a <b>x</b> c</p>` is `{"p": {"b": "x", "#text": "a  c"}}`.
//!
//! Limits: `check_data_depth` per element nesting (the root is 1) and
//! `check_data_nodes` per value created. The parser keeps its open elements
//! on a heap stack, so nesting never recurses.
//!
//! # Encoding
//!
//! The input must be a `Map` with one entry, the root element. The output is
//! `<?xml version="1.0" encoding="UTF-8"?>`, then the root, indented by 2
//! spaces, one element per line, ending in `\n`. For a map's entries:
//! - `@name` is an attribute and its value must be a scalar;
//! - `#text` is text. Beside child elements it goes on its own line, so its
//!   leading and trailing whitespace does not survive a decode;
//! - an `Array` is one element per item, all of that name;
//! - a `Map` is a nested element, and a scalar a text-only element, written
//!   inline: `<a>text</a>`, and `<a></a>` when empty.
//!
//! Scalars as text: `String` and `DateTime` as they are, `Int` in decimal,
//! `Float` as Python's `repr` (`1.0`, `1e+16`, `nan`), `Bool` as
//! `true`/`false`. Every type reads back as a `String`.
//!
//! `WouldLoseData` errors, with their `xml: ` messages:
//! - `the top level must be a map with one key, the root element`;
//! - `the root element cannot be an array`; `nested arrays`; `empty array`
//!   (its key would vanish);
//! - `null`; `attributes and #text must be scalars`; `duplicate key`;
//! - `invalid element or attribute name`, checked against the XML `Name`
//!   production after removing the `@` prefix;
//! - `control character` (anything below U+0020 but tab, LF and CR) and
//!   `noncharacter U+FFFE or U+FFFF`, which XML 1.0 can't hold.

mod chars;
mod decoder;
mod encoder;
mod probe;

pub use decoder::XmlDecoder;
pub use encoder::XmlEncoder;
pub use probe::XmlProbe;
