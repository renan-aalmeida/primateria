use crate::{EncodeOptions, FormatId, Limits, Object, Result};

pub trait Probe {
    fn probe(&self, head: &[u8]) -> Option<FormatId>;
}

pub trait Decoder {
    fn decode(&self, input: &[u8], limits: &Limits) -> Result<Object>;
}

pub trait Encoder {
    fn encode(&self, obj: &Object, opts: &EncodeOptions) -> Result<Vec<u8>>;
}
