use crate::{
    apply_orientation, picture, Block, Class, Confidence, DecodeContext, Decoder, Document,
    EncodeOptions, Encoder, Error, FormatId, Image, Inline, Limits, Object, PixelFormat, Probe,
    Result, Sequence,
};

/// The formats a conversion can use: a probe, a decoder and an encoder per [`FormatId`], each optional.
/// `primateria::registry()` returns one with every format compiled in.
#[derive(Default)]
pub struct Registry {
    probes: Vec<(FormatId, Box<dyn Probe>)>,
    decoders: Vec<(FormatId, Box<dyn Decoder>)>,
    encoders: Vec<(FormatId, Box<dyn Encoder>)>,
}

/// How many times `Limits::max_pixels` the pictures of one document may have
/// together, of those that are converted.
const PICTURES: u64 = 16;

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
        self.decode_in(input, from, &DecodeContext::with_registry(limits, self))
    }

    fn decode_in<'i>(
        &self,
        input: &'i [u8],
        from: FormatId,
        context: &DecodeContext<'_>,
    ) -> Result<Object<'i>> {
        context.limits().check_input_len(input.len())?;
        let decoder = self.decoder(from).ok_or(Error::UnsupportedFormat)?;
        decoder.decode(input, context)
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
    /// A probed source that does not convert to `to` gives `Error::ClassMismatch`
    /// before decoding (see `convert_from`).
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
    /// 2. `Error::ClassMismatch` unless `from.converts_to(to)`, before decoding
    /// 3. `decode_from(input, from, limits)`, but only the first picture where `to` does not
    ///    hold several of the kind `from` has, then `apply_orientation` for images, and
    ///    for documents PNG in place of the pictures that files of `to` do not hold. In
    ///    another class, an image is a page with each picture, data goes through
    ///    `Document::from_data`, and a document through `Document::to_data`
    /// 4. encoder for `to` → `Error::UnsupportedFormat` if not compiled in
    /// 5. `encoder.encode(&obj, opts)`; a JPEG, HEIC or AVIF becomes a lossy WebP of
    ///    quality 80 when `opts` has none, as keeping its pixels exactly takes several times
    ///    its size
    pub fn convert_from(
        &self,
        input: &[u8],
        from: FormatId,
        to: FormatId,
        limits: &Limits,
        opts: &EncodeOptions,
    ) -> Result<Vec<u8>> {
        self.convert_reporting(input, from, to, limits, opts)
            .map(|(output, _)| output)
    }

    /// `convert_from`, and whether `input` has more pictures than the output: `to` holds one
    /// only, or the next could not be read.
    pub fn convert_reporting(
        &self,
        input: &[u8],
        from: FormatId,
        to: FormatId,
        limits: &Limits,
        opts: &EncodeOptions,
    ) -> Result<(Vec<u8>, bool)> {
        opts.validate()?;
        if !from.converts_to(to) {
            return Err(Error::ClassMismatch {
                from: from.class(),
                to: to.class(),
            });
        }
        let mut context = DecodeContext::with_registry(limits, self);
        if !keeps_sequence(from, to) {
            context = context.only_first();
        }
        let mut more = false;
        let object = match self.decode_in(input, from, &context)? {
            Object::Image(image) => {
                more = image.more;
                if to.class() == Class::Document {
                    Object::Document(self.pages(input, from, image)?)
                } else {
                    Object::Image(apply_orientation(image)?)
                }
            }
            Object::Data(data) if to.class() == Class::Document => {
                Object::Document(Document::from_data(&data)?)
            }
            Object::Document(document) if to.class() == Class::Data => {
                Object::Data(document.to_data(opts.tables_only(), limits)?)
            }
            Object::Document(mut document) => {
                self.fit_pictures(&mut document.blocks, to, limits)?;
                Object::Document(document)
            }
            other => other,
        };
        let encoder = self.encoder(to).ok_or(Error::UnsupportedFormat)?;
        let mut opts = *opts;
        let is_lossy = matches!(from, FormatId::Jpeg | FormatId::Heic | FormatId::Avif);
        if is_lossy && to == FormatId::Webp && opts.quality().is_none() {
            opts = opts.with_quality(80);
        }
        Ok((encoder.encode(&object, &opts)?, more))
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

    /// Makes PNG files of the pictures that a document of format `to` cannot hold, and
    /// turns those upright that its readers would not. One that no decoder here reads
    /// stays as it is.
    fn fit_pictures(&self, blocks: &mut [Block], to: FormatId, limits: &Limits) -> Result<()> {
        let (holds, turns): (&[&str], bool) = match to {
            FormatId::Pdf => (&["png", "jpeg"], true),
            FormatId::Rtf => (&["png", "jpeg"], false),
            FormatId::Docx | FormatId::Odt => (&["png", "jpeg", "gif", "x-emf", "x-wmf"], false),
            FormatId::Text => return Ok(()),
            _ => (&["png", "jpeg", "gif", "webp", "svg+xml"], true),
        };
        let mut pixels = 0;
        picture::each_image(blocks, &mut |inline| {
            let Inline::Image { url, .. } = inline else {
                return Ok(());
            };
            let Some(bytes) = picture::from_url(url) else {
                return Ok(());
            };
            let Some(kind) = picture::kind(&bytes) else {
                return Ok(());
            };
            let turned = || picture::Jpeg::read(&bytes).is_some_and(|jpeg| jpeg.orientation != 1);
            let as_jpeg = kind == "jpeg" && holds.contains(&kind);
            if holds.contains(&kind) && (turns || kind != "jpeg" || !turned()) {
                return Ok(());
            }
            let id = self.probe(&bytes).filter(|id| id.class() == Class::Image);
            let context = DecodeContext::with_registry(limits, self).only_first();
            let Some(Ok(Object::Image(image))) = id.map(|id| self.decode_in(&bytes, id, &context))
            else {
                return Ok(());
            };
            // A small file can hold many pictures that are large once decoded.
            pixels += image.buffer.pixel_count();
            if pixels > PICTURES * limits.max_pixels {
                return Err(Error::LimitExceeded("pixels"));
            }
            let (id, options) = match as_jpeg {
                true => (FormatId::Jpeg, EncodeOptions::default().with_quality(95)),
                false => (FormatId::Png, EncodeOptions::default()),
            };
            if let Some(encoder) = self.encoder(id) {
                let image = Object::Image(apply_orientation(image)?);
                let bytes = encoder.encode(&image, &options)?;
                *url = picture::to_url(&bytes).unwrap_or_default();
            }
            Ok(())
        })
    }

    /// A document with a paragraph for the picture, and one for each page after it.
    fn pages(&self, input: &[u8], from: FormatId, mut image: Image) -> Result<Document> {
        let rest = match image.sequence.take() {
            Some(Sequence::Pages(pages)) => pages,
            _ => Vec::new(),
        };
        let mut blocks = vec![self.page(input, from, image)?];
        for image in rest {
            // Not the file, which has them all.
            blocks.push(self.page(&[], from, image)?);
        }
        Ok(Document { blocks })
    }

    /// A paragraph of one picture: the file itself where a PDF can hold it, or else a PNG
    /// file of `image`, which was read from it. For a HEIC or AVIF photo it is a JPEG file,
    /// as a PNG would take several times the size.
    fn page(&self, input: &[u8], from: FormatId, image: Image) -> Result<Block> {
        let stored = (image.buffer.width, image.buffer.height);
        let jpeg = || picture::Jpeg::read(input).is_some_and(|j| (j.width, j.height) == stored);
        let as_it_is = match from {
            FormatId::Jpeg => jpeg(),
            FormatId::Png => matches!(image.meta.orientation, None | Some(1)),
            _ => false,
        };
        let made;
        let bytes = if as_it_is {
            input
        } else {
            let is_opaque = matches!(image.buffer.format, PixelFormat::Rgb8 | PixelFormat::Gray8);
            let (id, options) = match from {
                FormatId::Heic | FormatId::Avif if is_opaque => {
                    (FormatId::Jpeg, EncodeOptions::default().with_quality(95))
                }
                _ => (FormatId::Png, EncodeOptions::default()),
            };
            let encoder = self.encoder(id).ok_or(Error::UnsupportedFormat)?;
            made = encoder.encode(&Object::Image(apply_orientation(image)?), &options)?;
            &made
        };
        if from != FormatId::Jpeg {
            // The encoder may have to decode the PNG file, which it does within these.
            Limits::default().check_dimensions(stored.0, stored.1)?;
        }
        let url = picture::to_url(bytes).ok_or(Error::UnsupportedFormat)?;
        let picture = Inline::Image {
            url,
            title: String::new(),
            alt: Vec::new(),
            width: None,
            height: None,
        };
        Ok(Block::Paragraph(vec![picture]))
    }
}

/// Whether files of `to` hold the pictures after the first one in a file of `from`.
fn keeps_sequence(from: FormatId, to: FormatId) -> bool {
    use FormatId::{Gif, Pdf, Png, Tiff, Webp};
    match from {
        Gif | Png | Webp => matches!(to, Gif | Png | Webp),
        Tiff => matches!(to, Tiff | Pdf),
        _ => false,
    }
}
