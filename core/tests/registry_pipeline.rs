//! Registry pipeline tests. Mock formats only: no real format crate is involved.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use midas_core::{
    Confidence, Decoder, EncodeOptions, Encoder, Error, FormatId, Image, ImageBuffer, Limits,
    Object, Probe, Registry, Result,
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
    result: Result<Object>,
    calls: Arc<AtomicUsize>,
}

impl Decoder for MockDecoder {
    fn decode(&self, _input: &[u8], _limits: &Limits) -> Result<Object> {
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

fn one_pixel_image() -> Object {
    let buffer = ImageBuffer::rgba8(1, 1, vec![1, 2, 3, 4]).unwrap();
    Object::Image(Image::new(buffer))
}

fn registry_with(
    probe_answer: Confidence,
    decode_result: Result<Object>,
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

fn probe_with(answers: &[(FormatId, Confidence)]) -> Option<FormatId> {
    let mut registry = Registry::new();
    for &(id, confidence) in answers {
        registry.register_probe(id, Box::new(FixedProbe(confidence)));
    }
    registry.probe(b"input")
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
