use crate::{DecodeContext, EncodeOptions, Object, Result};

/// How sure a probe is that the input is its format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Confidence {
    No,
    /// Plausible, but another format's full signature should win.
    Weak,
    Certain,
}

pub trait Probe {
    /// Sees the whole input.
    fn probe(&self, input: &[u8]) -> Confidence;
}

pub trait Decoder {
    /// Text in a data value may borrow from `input`.
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>>;
}

pub trait Encoder {
    fn encode(&self, obj: &Object<'_>, opts: &EncodeOptions) -> Result<Vec<u8>>;
}
