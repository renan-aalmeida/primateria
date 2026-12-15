use crate::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, FormatId, Limits, Object,
    Probe, Result,
};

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

    /// Id of the probe with the highest `Confidence`; on a tie the first
    /// registered wins. `None` when every probe answers `No`.
    pub fn probe(&self, input: &[u8]) -> Option<FormatId> {
        let mut best = (Confidence::No, None);
        for (id, probe) in &self.probes {
            let confidence = probe.probe(input);
            if confidence > best.0 {
                best = (confidence, Some(*id));
            }
        }
        best.1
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

    /// `convert_with(input, to, &Limits::default(), &EncodeOptions::default())`.
    pub fn convert(&self, input: &[u8], to: FormatId) -> Result<Vec<u8>> {
        self.convert_with(input, to, &Limits::default(), &EncodeOptions::default())
    }

    /// 1. `limits.check_input_len(input.len())`
    /// 2. `probe` → `Error::UnsupportedFormat` if nothing matches
    /// 3. decoder for the probed id → `Error::UnsupportedFormat` if not compiled in
    /// 4. `decoder.decode` with a `DecodeContext` whose nested decodes go
    ///    through this registry
    ///
    /// The pixels stay as stored; `meta.orientation` says how to turn them
    /// upright (see `apply_orientation`).
    pub fn decode(&self, input: &[u8], limits: &Limits) -> Result<Object> {
        limits.check_input_len(input.len())?;
        let from = self.probe(input).ok_or(Error::UnsupportedFormat)?;
        let decoder = self.decoder(from).ok_or(Error::UnsupportedFormat)?;
        decoder.decode(input, &DecodeContext::with_registry(limits, self))
    }

    /// `convert_with(input, to, limits, &EncodeOptions::default())`.
    pub fn convert_with_limits(
        &self,
        input: &[u8],
        limits: &Limits,
        to: FormatId,
    ) -> Result<Vec<u8>> {
        self.convert_with(input, to, limits, &EncodeOptions::default())
    }

    /// 1. `opts.validate()` → `Error::InvalidOption`, before any decoding
    /// 2. `decode(input, limits)`, then `apply_orientation` so images come out upright
    /// 3. encoder for `to` → `Error::UnsupportedFormat` if not compiled in
    /// 4. `encoder.encode(&obj, opts)`
    pub fn convert_with(
        &self,
        input: &[u8],
        to: FormatId,
        limits: &Limits,
        opts: &EncodeOptions,
    ) -> Result<Vec<u8>> {
        opts.validate()?;
        let object = match self.decode(input, limits)? {
            Object::Image(image) => Object::Image(crate::apply_orientation(image)?),
            other => other,
        };
        let encoder = self.encoder(to).ok_or(Error::UnsupportedFormat)?;
        encoder.encode(&object, opts)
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
