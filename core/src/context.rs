use crate::{Error, FormatId, Limits, Object, Registry, Result};

/// Deepest `decode_nested` level; the top-level decode is depth 0.
const MAX_NESTING_DEPTH: u8 = 2;

/// What a `Decoder` gets besides its input: the limits, and a way for a
/// container to decode an embedded payload with another registered format
/// without the format crates depending on each other.
pub struct DecodeContext<'a> {
    limits: Limits,
    registry: Option<&'a Registry>,
    depth: u8,
    first: bool,
}

impl<'a> DecodeContext<'a> {
    /// A context without a registry: a decoder used on its own works as
    /// before, and `decode_nested` is `UnsupportedFeature("nested image")`.
    pub fn new(limits: &Limits) -> Self {
        DecodeContext {
            limits: *limits,
            registry: None,
            depth: 0,
            first: false,
        }
    }

    pub(crate) fn with_registry(limits: &Limits, registry: &'a Registry) -> Self {
        DecodeContext {
            registry: Some(registry),
            ..Self::new(limits)
        }
    }

    /// The same context for a caller with use for one picture only.
    pub fn only_first(self) -> Self {
        DecodeContext {
            first: true,
            ..self
        }
    }

    /// Whether to read only the first picture of a file, and set
    /// [`Image::more`](crate::Image::more) if another follows.
    pub fn stops_at_first(&self) -> bool {
        self.first
    }

    /// The limits this decode must stay within.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Decodes `input` with the registered decoder for `id`, under the same
    /// limits, one nesting level deeper; of an image, the first picture.
    ///
    /// `LimitExceeded("nesting")` past depth 2; `UnsupportedFeature("nested
    /// image")` without a registry or without a decoder for `id`.
    pub fn decode_nested<'i>(&self, id: FormatId, input: &'i [u8]) -> Result<Object<'i>> {
        let depth = self.depth + 1;
        if depth > MAX_NESTING_DEPTH {
            return Err(Error::LimitExceeded("nesting"));
        }
        let decoder = self
            .registry
            .and_then(|registry| registry.decoder(id))
            .ok_or(Error::UnsupportedFeature("nested image"))?;
        decoder.decode(
            input,
            &DecodeContext {
                limits: self.limits,
                registry: self.registry,
                depth,
                first: true,
            },
        )
    }
}
