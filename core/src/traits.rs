use crate::{EncodeOptions, Limits, Object, Result};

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
    fn decode(&self, input: &[u8], limits: &Limits) -> Result<Object>;
}

pub trait Encoder {
    fn encode(&self, obj: &Object, opts: &EncodeOptions) -> Result<Vec<u8>>;
}
