use crate::{DecodeContext, EncodeOptions, Object, Result};

/// How sure a probe is that the input is its format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Confidence {
    /// Not this format.
    No,
    /// Plausible, but another format's full signature should win.
    Weak,
    /// The format's signature matches.
    Certain,
}

/// Tells how likely an input is to be one format.
///
/// `Send + Sync` so a [`Registry`](crate::Registry) can be shared across threads.
pub trait Probe: Send + Sync {
    /// Sees the whole input.
    fn probe(&self, input: &[u8]) -> Confidence;
}

/// Reads one format into an [`Object`].
///
/// `Send + Sync` so a [`Registry`](crate::Registry) can be shared across threads.
pub trait Decoder: Send + Sync {
    /// Text in a data value may borrow from `input`.
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>>;
}

/// Writes an [`Object`] in one format.
///
/// `Send + Sync` so a [`Registry`](crate::Registry) can be shared across threads.
pub trait Encoder: Send + Sync {
    /// Writes `obj` in this format. A value the format can't hold is `WouldLoseData`, never a silent change.
    fn encode(&self, obj: &Object<'_>, opts: &EncodeOptions) -> Result<Vec<u8>>;
}
