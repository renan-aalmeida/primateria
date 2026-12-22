use crate::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, FormatId, Limits, Object,
    Probe, Result,
};

/// The formats a conversion can use: a probe, a decoder and an encoder per [`FormatId`], each optional.
/// `primateria::registry()` returns one with every format compiled in.
#[derive(Default)]
pub struct Registry {
    probes: Vec<(FormatId, Box<dyn Probe>)>,
    decoders: Vec<(FormatId, Box<dyn Decoder>)>,
    encoders: Vec<(FormatId, Box<dyn Encoder>)>,
}

impl Registry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a probe for `id`. Probes answer in registration order; see [`Registry::detect`].
    pub fn register_probe(&mut self, id: FormatId, probe: Box<dyn Probe>) -> &mut Self {
        self.probes.push((id, probe));
        self
    }

    /// Adds a decoder for `id`. If `id` already has one, the first stays in use.
    pub fn register_decoder(&mut self, id: FormatId, decoder: Box<dyn Decoder>) -> &mut Self {
        self.decoders.push((id, decoder));
        self
    }

    /// Adds an encoder for `id`. If `id` already has one, the first stays in use.
    pub fn register_encoder(&mut self, id: FormatId, encoder: Box<dyn Encoder>) -> &mut Self {
        self.encoders.push((id, encoder));
        self
    }

    /// Id of the probe with the highest `Confidence`; on a tie the first
    /// registered wins. `None` when every probe answers `No`.
    /// Same as `detect(input, None)`.
    pub fn probe(&self, input: &[u8]) -> Option<FormatId> {
        self.detect(input, None)
    }

    /// Id of the probe with the highest `Confidence`. A `Certain` answer wins.
    /// Otherwise `hint` wins if its probe answers at least `Weak`. Otherwise
    /// the first `Weak` in registration order. On a tie the hint wins, else
    /// the first registered. `None` when every probe answers `No`.
    pub fn detect(&self, input: &[u8], hint: Option<FormatId>) -> Option<FormatId> {
        let mut best = (Confidence::No, None);
        for (id, probe) in &self.probes {
            let confidence = probe.probe(input);
            let hint_ties =
                confidence == best.0 && confidence > Confidence::No && hint == Some(*id);
            if confidence > best.0 || hint_ties {
                best = (confidence, Some(*id));
            }
        }
        best.1
    }

    /// The first decoder registered for `id`.
    pub fn decoder(&self, id: FormatId) -> Option<&dyn Decoder> {
        self.decoders
            .iter()
            .find(|(registered, _)| *registered == id)
            .map(|(_, decoder)| decoder.as_ref())
    }

    /// The first encoder registered for `id`.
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
    pub fn decode<'i>(&self, input: &'i [u8], limits: &Limits) -> Result<Object<'i>> {
        limits.check_input_len(input.len())?;
        let from = self.detect(input, None).ok_or(Error::UnsupportedFormat)?;
        self.decode_from(input, from, limits)
    }

    /// `decode` with the source format forced to `from`; no probe runs.
    /// 1. `limits.check_input_len(input.len())`
    /// 2. decoder for `from` → `Error::UnsupportedFormat` if not compiled in
    /// 3. `decoder.decode`, as in `decode`
    pub fn decode_from<'i>(
        &self,
        input: &'i [u8],
        from: FormatId,
        limits: &Limits,
    ) -> Result<Object<'i>> {
        limits.check_input_len(input.len())?;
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
    ///
    /// A probed source whose class differs from `to`'s gives
    /// `Error::ClassMismatch` before decoding (see `convert_from`).
    pub fn convert_with(
        &self,
        input: &[u8],
        to: FormatId,
        limits: &Limits,
        opts: &EncodeOptions,
    ) -> Result<Vec<u8>> {
        opts.validate()?;
        limits.check_input_len(input.len())?;
        let from = self.detect(input, None).ok_or(Error::UnsupportedFormat)?;
        self.convert_from(input, from, to, limits, opts)
    }

    /// `convert_with` with the source format forced to `from`; no probe runs.
    /// 1. `opts.validate()` → `Error::InvalidOption`
    /// 2. `Error::ClassMismatch` if `from.class() != to.class()`, before decoding
    /// 3. `decode_from(input, from, limits)`, then `apply_orientation` for images
    /// 4. encoder for `to` → `Error::UnsupportedFormat` if not compiled in
    /// 5. `encoder.encode(&obj, opts)`; a JPEG becomes a lossy WebP of quality 80
    ///    when `opts` has none, as keeping its pixels exactly takes several times its size
    pub fn convert_from(
        &self,
        input: &[u8],
        from: FormatId,
        to: FormatId,
        limits: &Limits,
        opts: &EncodeOptions,
    ) -> Result<Vec<u8>> {
        opts.validate()?;
        if from.class() != to.class() {
            return Err(Error::ClassMismatch {
                from: from.class(),
                to: to.class(),
            });
        }
        let object = match self.decode_from(input, from, limits)? {
            Object::Image(image) => Object::Image(crate::apply_orientation(image)?),
            other => other,
        };
        let encoder = self.encoder(to).ok_or(Error::UnsupportedFormat)?;
        let mut opts = *opts;
        if (from, to, opts.quality()) == (FormatId::Jpeg, FormatId::Webp, None) {
            opts = opts.with_quality(80);
        }
        encoder.encode(&object, &opts)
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
