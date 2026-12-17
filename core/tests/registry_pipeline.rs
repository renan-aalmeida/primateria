//! Registry pipeline tests. Mock formats only: no real format crate is involved.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use primateria_core::{
    Class, Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, FormatId, Image,
    ImageBuffer, Limits, Object, Probe, Registry, Result,
};

struct MockProbe {
    answer: Confidence,
    seen_input_len: Arc<AtomicUsize>,
}

impl Probe for MockProbe {
    fn probe(&self, input: &[u8]) -> Confidence {
        self.seen_input_len.store(input.len(), Ordering::SeqCst);
        self.answer
    }
}

struct MockDecoder {
    result: Result<Object<'static>>,
    calls: Arc<AtomicUsize>,
}

impl Decoder for MockDecoder {
    fn decode<'a>(&self, _input: &'a [u8], _ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match &self.result {
            Ok(obj) => Ok(obj.clone()),
            Err(Error::UnsupportedFeature(s)) => Err(Error::UnsupportedFeature(s)),
            Err(Error::Corrupt(s)) => Err(Error::Corrupt(s)),
            Err(Error::UnsupportedFormat) => Err(Error::UnsupportedFormat),
            Err(Error::LimitExceeded(s)) => Err(Error::LimitExceeded(s)),
            Err(Error::Io(e)) => Err(Error::Io(std::io::Error::new(e.kind(), e.to_string()))),
            Err(_) => unreachable!("tests only store the variants above"),
        }
    }
}

struct MockEncoder {
    bytes: Vec<u8>,
    seen: Arc<AtomicBool>,
    seen_width: Arc<AtomicU64>,
}

impl Encoder for MockEncoder {
    fn encode(&self, obj: &Object, _opts: &EncodeOptions) -> Result<Vec<u8>> {
        self.seen.store(true, Ordering::SeqCst);
        if let Some(image) = obj.as_image() {
            self.seen_width
                .store(u64::from(image.buffer.width), Ordering::SeqCst);
        }
        Ok(self.bytes.clone())
    }
}

fn one_pixel_image() -> Object<'static> {
    let buffer = ImageBuffer::rgba8(1, 1, vec![1, 2, 3, 4]).unwrap();
    Object::Image(Image::new(buffer))
}

fn registry_with(
    probe_answer: Confidence,
    decode_result: Result<Object<'static>>,
) -> (
    Registry,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
    Arc<AtomicBool>,
    Arc<AtomicU64>,
) {
    let head_len = Arc::new(AtomicUsize::new(usize::MAX));
    let decode_calls = Arc::new(AtomicUsize::new(0));
    let encode_called = Arc::new(AtomicBool::new(false));
    let encode_width = Arc::new(AtomicU64::new(0));

    let mut registry = Registry::new();
    registry.register_probe(
        FormatId::Webp,
        Box::new(MockProbe {
            answer: probe_answer,
            seen_input_len: head_len.clone(),
        }),
    );
    registry.register_decoder(
        FormatId::Webp,
        Box::new(MockDecoder {
            result: decode_result,
            calls: decode_calls.clone(),
        }),
    );
    registry.register_encoder(
        FormatId::Png,
        Box::new(MockEncoder {
            bytes: b"png".to_vec(),
            seen: encode_called.clone(),
            seen_width: encode_width.clone(),
        }),
    );

    (
        registry,
        head_len,
        decode_calls,
        encode_called,
        encode_width,
    )
}

#[test]
fn convert_probes_decodes_and_encodes() {
    let (registry, _head, _calls, encode_called, encode_width) =
        registry_with(Confidence::Certain, Ok(one_pixel_image()));

    let converted = registry.convert(&[1, 2, 3], FormatId::Png).unwrap();
    assert_eq!(converted, b"png".to_vec());
    assert!(encode_called.load(Ordering::SeqCst));
    assert_eq!(encode_width.load(Ordering::SeqCst), 1);
}

#[test]
fn convert_applies_orientation_but_decode_does_not() {
    let mut image = Image::new(ImageBuffer::rgba8(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap());
    image.meta.orientation = Some(6);
    let (registry, _head, _calls, _enc, encode_width) =
        registry_with(Confidence::Certain, Ok(Object::Image(image)));

    let decoded = registry.decode(&[1], &Limits::default()).unwrap();
    let decoded = decoded.as_image().unwrap();
    assert_eq!(decoded.buffer.width, 2, "decode keeps the stored pixels");
    assert_eq!(decoded.meta.orientation, Some(6));

    registry.convert(&[1], FormatId::Png).unwrap();
    assert_eq!(
        encode_width.load(Ordering::SeqCst),
        1,
        "2x1 turned into 1x2"
    );
    encode_width.store(0, Ordering::SeqCst);
    registry
        .convert_with_limits(&[1], &Limits::default(), FormatId::Png)
        .unwrap();
    assert_eq!(encode_width.load(Ordering::SeqCst), 1);
}

#[test]
fn convert_without_probe_match_is_unsupported_format() {
    let (registry, _head, decode_calls, _enc, _w) =
        registry_with(Confidence::No, Ok(one_pixel_image()));

    let err = registry.convert(&[1, 2, 3], FormatId::Png).unwrap_err();
    assert!(matches!(err, Error::UnsupportedFormat));
    assert_eq!(decode_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn convert_to_format_without_encoder_is_unsupported_format() {
    let (registry, _head, decode_calls, _enc, _w) =
        registry_with(Confidence::Certain, Ok(one_pixel_image()));

    let err = registry.convert(&[1, 2, 3], FormatId::Bmp).unwrap_err();
    assert!(matches!(err, Error::UnsupportedFormat));
    assert_eq!(decode_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn convert_propagates_decoder_error() {
    let (registry, _head, _calls, _enc, _w) =
        registry_with(Confidence::Certain, Err(Error::Corrupt("boom")));

    let err = registry.convert(&[1, 2, 3], FormatId::Png).unwrap_err();
    assert!(matches!(err, Error::Corrupt("boom")));
}

#[test]
fn convert_checks_input_bytes_before_decoding() {
    let (registry, _head, decode_calls, _enc, _w) =
        registry_with(Confidence::Certain, Ok(one_pixel_image()));

    let limits = Limits {
        max_input_bytes: 2,
        ..Limits::default()
    };
    let err = registry
        .convert_with_limits(&[1, 2, 3], &limits, FormatId::Png)
        .unwrap_err();
    assert!(matches!(err, Error::LimitExceeded("input bytes")));
    assert_eq!(decode_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn formats_lists_registered_ids() {
    let mut registry = Registry::new();
    registry.register_decoder(
        FormatId::Webp,
        Box::new(MockDecoder {
            result: Ok(one_pixel_image()),
            calls: Arc::new(AtomicUsize::new(0)),
        }),
    );
    registry.register_encoder(
        FormatId::Png,
        Box::new(MockEncoder {
            bytes: Vec::new(),
            seen: Arc::new(AtomicBool::new(false)),
            seen_width: Arc::new(AtomicU64::new(0)),
        }),
    );

    assert_eq!(registry.formats(), vec![FormatId::Png, FormatId::Webp]);
}

#[test]
fn empty_registry_reports_unsupported() {
    let registry = Registry::new();
    let err = registry.convert(&[0], FormatId::Png).unwrap_err();
    assert!(matches!(err, Error::UnsupportedFormat));
}

#[test]
fn probe_sees_the_whole_input() {
    let (registry, input_len, _calls, _enc, _w) =
        registry_with(Confidence::Certain, Ok(one_pixel_image()));

    assert_eq!(registry.probe(&[0u8; 100]), Some(FormatId::Webp));
    assert_eq!(input_len.load(Ordering::SeqCst), 100);
}

struct FixedProbe(Confidence);

impl Probe for FixedProbe {
    fn probe(&self, _input: &[u8]) -> Confidence {
        self.0
    }
}

fn fixed_probes(answers: &[(FormatId, Confidence)]) -> Registry {
    let mut registry = Registry::new();
    for &(id, confidence) in answers {
        registry.register_probe(id, Box::new(FixedProbe(confidence)));
    }
    registry
}

fn probe_with(answers: &[(FormatId, Confidence)]) -> Option<FormatId> {
    fixed_probes(answers).probe(b"input")
}

fn detect_with(answers: &[(FormatId, Confidence)], hint: FormatId) -> Option<FormatId> {
    fixed_probes(answers).detect(b"input", Some(hint))
}

#[test]
fn detect_certain_beats_hint() {
    use Confidence::{Certain, Weak};
    assert_eq!(
        detect_with(
            &[(FormatId::Bmp, Weak), (FormatId::Png, Certain)],
            FormatId::Bmp
        ),
        Some(FormatId::Png)
    );
    assert_eq!(
        detect_with(
            &[(FormatId::Png, Certain), (FormatId::Bmp, Weak)],
            FormatId::Bmp
        ),
        Some(FormatId::Png)
    );
    // Among several Certain answers the hint takes the tie.
    assert_eq!(
        detect_with(
            &[(FormatId::Png, Certain), (FormatId::Bmp, Certain)],
            FormatId::Bmp
        ),
        Some(FormatId::Bmp)
    );
}

#[test]
fn detect_hint_beats_registration_order_among_weak() {
    use Confidence::{No, Weak};
    let answers = [
        (FormatId::Bmp, Weak),
        (FormatId::Tga, No),
        (FormatId::Png, Weak),
    ];
    assert_eq!(detect_with(&answers, FormatId::Png), Some(FormatId::Png));
    assert_eq!(
        fixed_probes(&answers).detect(b"input", None),
        Some(FormatId::Bmp)
    );
}

#[test]
fn detect_ignores_hint_whose_probe_says_no() {
    use Confidence::{No, Weak};
    let answers = [(FormatId::Bmp, Weak), (FormatId::Png, No)];
    assert_eq!(detect_with(&answers, FormatId::Png), Some(FormatId::Bmp));
    // A hint with no probe at all is ignored the same way.
    assert_eq!(detect_with(&answers, FormatId::Gif), Some(FormatId::Bmp));
}

#[test]
fn detect_none_when_all_no() {
    use Confidence::No;
    assert_eq!(
        detect_with(&[(FormatId::Bmp, No), (FormatId::Png, No)], FormatId::Png),
        None
    );
    assert_eq!(detect_with(&[], FormatId::Png), None);
}

#[test]
fn convert_from_class_mismatch_before_decode() {
    let (mut registry, _head, decode_calls, _enc, _w) =
        registry_with(Confidence::Certain, Ok(one_pixel_image()));
    let wav_called = Arc::new(AtomicBool::new(false));
    registry.register_encoder(
        FormatId::Wav,
        Box::new(MockEncoder {
            bytes: b"wav".to_vec(),
            seen: wav_called.clone(),
            seen_width: Arc::new(AtomicU64::new(0)),
        }),
    );
    let (limits, opts) = (Limits::default(), EncodeOptions::default());

    let forced = registry
        .convert_from(&[1], FormatId::Webp, FormatId::Wav, &limits, &opts)
        .unwrap_err();
    let probed = registry.convert(&[1], FormatId::Wav).unwrap_err();
    for err in [forced, probed] {
        assert!(
            matches!(
                err,
                Error::ClassMismatch {
                    from: Class::Image,
                    to: Class::Audio
                }
            ),
            "{err:?}"
        );
    }
    assert_eq!(decode_calls.load(Ordering::SeqCst), 0);
    assert!(!wav_called.load(Ordering::SeqCst));
}

#[test]
fn convert_from_forces_source_even_when_probe_says_no() {
    let (registry, _head, decode_calls, encode_called, _w) =
        registry_with(Confidence::No, Ok(one_pixel_image()));
    let (limits, opts) = (Limits::default(), EncodeOptions::default());

    let converted = registry
        .convert_from(&[1], FormatId::Webp, FormatId::Png, &limits, &opts)
        .unwrap();
    assert_eq!(converted, b"png".to_vec());
    assert_eq!(decode_calls.load(Ordering::SeqCst), 1);
    assert!(encode_called.load(Ordering::SeqCst));
    assert!(matches!(
        registry.decode_from(&[1], FormatId::Png, &limits),
        Err(Error::UnsupportedFormat)
    ));
    let no_bytes = Limits {
        max_input_bytes: 0,
        ..Limits::default()
    };
    assert!(matches!(
        registry.decode_from(&[1], FormatId::Webp, &no_bytes),
        Err(Error::LimitExceeded("input bytes"))
    ));
    assert_eq!(decode_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn confidence_orders_no_weak_certain() {
    assert!(Confidence::No < Confidence::Weak);
    assert!(Confidence::Weak < Confidence::Certain);
}

#[test]
fn probe_tie_goes_to_the_first_registered() {
    use Confidence::{Certain, Weak};
    assert_eq!(
        probe_with(&[(FormatId::Bmp, Weak), (FormatId::Png, Weak)]),
        Some(FormatId::Bmp)
    );
    assert_eq!(
        probe_with(&[(FormatId::Png, Certain), (FormatId::Bmp, Certain)]),
        Some(FormatId::Png)
    );
}

#[test]
fn probe_weak_loses_to_certain_in_any_order() {
    use Confidence::{Certain, No, Weak};
    assert_eq!(
        probe_with(&[(FormatId::Bmp, Weak), (FormatId::Png, Certain)]),
        Some(FormatId::Png)
    );
    assert_eq!(
        probe_with(&[(FormatId::Png, Certain), (FormatId::Bmp, Weak)]),
        Some(FormatId::Png)
    );
    assert_eq!(
        probe_with(&[(FormatId::Png, No), (FormatId::Bmp, Weak)]),
        Some(FormatId::Bmp)
    );
}

#[test]
fn probe_with_every_answer_no_is_none() {
    use Confidence::No;
    assert_eq!(
        probe_with(&[(FormatId::Bmp, No), (FormatId::Png, No)]),
        None
    );
    assert_eq!(probe_with(&[]), None);
}

/// Decodes its input as a nested `FormatId::Png` payload and counts its calls.
struct NestingDecoder {
    calls: Arc<AtomicUsize>,
}

impl Decoder for NestingDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        ctx.decode_nested(FormatId::Png, input)
    }
}

/// Records the limits it was handed and returns one pixel.
struct LimitsDecoder {
    seen_max_pixels: Arc<AtomicU64>,
}

impl Decoder for LimitsDecoder {
    fn decode<'a>(&self, _input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        self.seen_max_pixels
            .store(ctx.limits().max_pixels, Ordering::SeqCst);
        Ok(one_pixel_image())
    }
}

fn nesting_registry(png: Box<dyn Decoder>) -> Registry {
    let mut registry = Registry::new();
    registry
        .register_probe(FormatId::Webp, Box::new(FixedProbe(Confidence::Certain)))
        .register_decoder(
            FormatId::Webp,
            Box::new(NestingDecoder {
                calls: Arc::new(AtomicUsize::new(0)),
            }),
        )
        .register_decoder(FormatId::Png, png);
    registry
}

#[test]
fn nested_decode_uses_the_registered_decoder_and_the_same_limits() {
    let seen_max_pixels = Arc::new(AtomicU64::new(0));
    let registry = nesting_registry(Box::new(LimitsDecoder {
        seen_max_pixels: seen_max_pixels.clone(),
    }));
    let limits = Limits {
        max_pixels: 7,
        ..Limits::default()
    };

    assert_eq!(registry.decode(b"x", &limits).unwrap(), one_pixel_image());
    assert_eq!(seen_max_pixels.load(Ordering::SeqCst), 7);
}

#[test]
fn nesting_deeper_than_two_is_limit_exceeded() {
    let calls = Arc::new(AtomicUsize::new(0));
    let registry = nesting_registry(Box::new(NestingDecoder {
        calls: calls.clone(),
    }));

    // Depth 0 is the Webp decoder; the Png decoder runs at depths 1 and 2,
    // and its request for depth 3 is refused.
    let err = registry.decode(b"x", &Limits::default()).unwrap_err();
    assert!(matches!(err, Error::LimitExceeded("nesting")), "{err:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn nested_decode_without_registry_or_decoder_is_unsupported() {
    let limits = Limits::default();
    let err = DecodeContext::new(&limits)
        .decode_nested(FormatId::Png, b"x")
        .unwrap_err();
    assert!(matches!(err, Error::UnsupportedFeature("nested image")));

    let mut registry = Registry::new();
    registry
        .register_probe(FormatId::Webp, Box::new(FixedProbe(Confidence::Certain)))
        .register_decoder(
            FormatId::Webp,
            Box::new(NestingDecoder {
                calls: Arc::new(AtomicUsize::new(0)),
            }),
        );
    let err = registry.decode(b"x", &limits).unwrap_err();
    assert!(matches!(err, Error::UnsupportedFeature("nested image")));
}

#[test]
fn decoder_without_registry_sees_the_given_limits() {
    let limits = Limits {
        max_dimension: 3,
        ..Limits::default()
    };
    assert_eq!(DecodeContext::new(&limits).limits(), &limits);
}

#[test]
fn convert_with_rejects_quality_out_of_range_before_decoding() {
    let (registry, _head, decode_calls, encode_called, _w) =
        registry_with(Confidence::Certain, Ok(one_pixel_image()));

    for quality in [0u8, 101, 255] {
        let opts = EncodeOptions::default().with_quality(quality);
        let err = registry
            .convert_with(&[1, 2, 3], FormatId::Png, &Limits::default(), &opts)
            .unwrap_err();
        assert!(
            matches!(err, Error::InvalidOption("quality must be 1..=100")),
            "quality {quality}: {err:?}"
        );
    }
    assert_eq!(decode_calls.load(Ordering::SeqCst), 0);
    assert!(!encode_called.load(Ordering::SeqCst));
}

#[test]
fn convert_with_accepts_quality_bounds() {
    let (registry, _head, _calls, _enc, _w) =
        registry_with(Confidence::Certain, Ok(one_pixel_image()));

    for quality in [1u8, 100] {
        let opts = EncodeOptions::default().with_quality(quality);
        let converted = registry
            .convert_with(&[1, 2, 3], FormatId::Png, &Limits::default(), &opts)
            .unwrap();
        assert_eq!(converted, b"png".to_vec());
    }
}

#[test]
fn registry_is_send_and_sync() {
    fn shareable<T: Send + Sync>() {}
    shareable::<Registry>();
}
