use crate::{Decoder, EncodeOptions, Encoder, Error, FormatId, Limits, Probe, Result};

/// Number of leading bytes handed to `Probe::probe`.
pub const PROBE_HEAD_LEN: usize = 16;

#[derive(Default)]
pub struct Registry {
    probes: Vec<(FormatId, Box<dyn Probe>)>,
    decoders: Vec<(FormatId, Box<dyn Decoder>)>,
    encoders: Vec<(FormatId, Box<dyn Encoder>)>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_probe(&mut self, id: FormatId, probe: Box<dyn Probe>) -> &mut Self {
        self.probes.push((id, probe));
        self
    }

    pub fn register_decoder(&mut self, id: FormatId, decoder: Box<dyn Decoder>) -> &mut Self {
        self.decoders.push((id, decoder));
        self
    }

    pub fn register_encoder(&mut self, id: FormatId, encoder: Box<dyn Encoder>) -> &mut Self {
        self.encoders.push((id, encoder));
        self
    }

    /// First registered probe that returns `Some`; the returned id is the probe's own answer.
    pub fn probe(&self, input: &[u8]) -> Option<FormatId> {
        let head = &input[..input.len().min(PROBE_HEAD_LEN)];
        self.probes.iter().find_map(|(_, probe)| probe.probe(head))
    }

    pub fn decoder(&self, id: FormatId) -> Option<&dyn Decoder> {
        self.decoders
            .iter()
            .find(|(registered, _)| *registered == id)
            .map(|(_, decoder)| decoder.as_ref())
    }

    pub fn encoder(&self, id: FormatId) -> Option<&dyn Encoder> {
        self.encoders
            .iter()
            .find(|(registered, _)| *registered == id)
            .map(|(_, encoder)| encoder.as_ref())
    }

    /// `convert_with_limits(input, &Limits::default(), to)`.
    pub fn convert(&self, input: &[u8], to: FormatId) -> Result<Vec<u8>> {
        self.convert_with_limits(input, &Limits::default(), to)
    }

    /// 1. `limits.check_input_len(input.len())`
    /// 2. `probe` → `Error::UnsupportedFormat` if nothing matches
    /// 3. decoder for the probed id → `Error::UnsupportedFormat` if not compiled in
    /// 4. `decoder.decode(input, limits)`
    /// 5. encoder for `to` → `Error::UnsupportedFormat` if not compiled in
    /// 6. `encoder.encode(&obj, &EncodeOptions::default())`
    pub fn convert_with_limits(
        &self,
        input: &[u8],
        limits: &Limits,
        to: FormatId,
    ) -> Result<Vec<u8>> {
        limits.check_input_len(input.len())?;
        let from = self.probe(input).ok_or(Error::UnsupportedFormat)?;
        let decoder = self.decoder(from).ok_or(Error::UnsupportedFormat)?;
        let object = decoder.decode(input, limits)?;
        let encoder = self.encoder(to).ok_or(Error::UnsupportedFormat)?;
        encoder.encode(&object, &EncodeOptions::default())
    }

    /// Sorted, deduplicated ids that have a decoder or an encoder.
    pub fn formats(&self) -> Vec<FormatId> {
        let mut ids: Vec<FormatId> = self
            .decoders
            .iter()
            .map(|(id, _)| *id)
            .chain(self.encoders.iter().map(|(id, _)| *id))
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }
}
