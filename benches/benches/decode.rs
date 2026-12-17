#![deny(unsafe_code)]
//! Mean decode throughput, pixels/s, per format.
//!
//! Fixtures are read and decoded once in setup so only the measured decode call
//! runs inside `iter`; `black_box` wraps both the input slice and the returned
//! object so LLVM cannot fold the work away.
use std::time::Duration;

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use primateria_benches::{fixture, pixel_count, synthetic_image, DECODE_SIZE, SMALL_SIZE};
use primateria_core::{DecodeContext, Decoder, EncodeOptions, Encoder, Limits, Object};
use primateria_format_bmp::{BmpDecoder, BmpEncoder};
use primateria_format_gif::{GifDecoder, GifEncoder};
use primateria_format_jpeg::{JpegDecoder, JpegEncoder};
use primateria_format_png::{PngDecoder, PngEncoder};
use primateria_format_tiff::{TiffDecoder, TiffEncoder};
use primateria_format_webp::{WebpDecoder, WebpEncoder};

/// Fixture benches: 50 samples, 1 s warm-up, 5 s measurement.
fn fixtures(
    c: &mut Criterion,
    group_id: &str,
    decode: fn(&[u8]) -> Object,
    inputs: &[(&str, &str)],
) {
    let mut group = c.benchmark_group(group_id);
    group
        .sample_size(50)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(5));
    for &(id, file) in inputs {
        let bytes = fixture(file);
        let pixels = pixel_count(&decode(&bytes));
        eprintln!("{group_id}/{id}: {} bytes, {pixels} px", bytes.len());
        group.throughput(Throughput::Elements(pixels));
        group.bench_function(id, |b| b.iter(|| black_box(decode(black_box(&bytes)))));
    }
    group.finish();
}

/// Synthetic benches: 20 samples, 2 s warm-up, 10 s measurement; `encoded` is the
/// format's own encoder applied once to `synthetic_image`.
fn synthetic(
    c: &mut Criterion,
    group_id: &str,
    id: &str,
    encoded: Vec<u8>,
    decode: fn(&[u8]) -> Object,
) {
    let pixels = pixel_count(&decode(&encoded));
    let mut group = c.benchmark_group(group_id);
    group
        .sample_size(20)
        .warm_up_time(Duration::from_secs(2))
        .measurement_time(Duration::from_secs(10));
    group.throughput(Throughput::Elements(pixels));
    eprintln!("{group_id}/{id}: {} bytes, {pixels} px", encoded.len());
    group.bench_function(id, |b| b.iter(|| black_box(decode(black_box(&encoded)))));
    group.finish();
}

fn png_bytes(bytes: &[u8]) -> Object {
    PngDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("png input decodes")
}

fn webp_bytes(bytes: &[u8]) -> Object {
    WebpDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("webp fixture decodes")
}

fn jpeg_bytes(bytes: &[u8]) -> Object {
    JpegDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("jpeg fixture decodes")
}

fn bmp_bytes(bytes: &[u8]) -> Object {
    BmpDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("bmp fixture decodes")
}

fn gif_bytes(bytes: &[u8]) -> Object {
    GifDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("gif fixture decodes")
}

fn tiff_bytes(bytes: &[u8]) -> Object {
    TiffDecoder
        .decode(bytes, &DecodeContext::new(&Limits::default()))
        .expect("tiff fixture decodes")
}

fn png(c: &mut Criterion) {
    let small = PngEncoder
        .encode(&synthetic_image(SMALL_SIZE), &EncodeOptions::default())
        .expect("png encode");
    synthetic(c, "png/decode", "64x64", small, png_bytes);
    let full = PngEncoder
        .encode(&synthetic_image(DECODE_SIZE), &EncodeOptions::default())
        .expect("png encode");
    synthetic(c, "png/decode", "1024x1024", full, png_bytes);
}

fn webp(c: &mut Criterion) {
    fixtures(
        c,
        "webp/decode",
        webp_bytes,
        &[("lossless", "lossless.webp"), ("palette", "palette.webp")],
    );
    let encoded = WebpEncoder
        .encode(&synthetic_image(DECODE_SIZE), &EncodeOptions::default())
        .expect("webp encode");
    synthetic(c, "webp/decode", "1024x1024", encoded, webp_bytes);
}

fn jpeg(c: &mut Criterion) {
    fixtures(
        c,
        "jpeg/decode",
        jpeg_bytes,
        &[
            ("baseline-444", "baseline-444.jpg"),
            ("baseline-420", "baseline-420.jpg"),
            ("gray", "gray.jpg"),
        ],
    );
    let encoded = JpegEncoder
        .encode(&synthetic_image(DECODE_SIZE), &EncodeOptions::default())
        .expect("jpeg encode");
    synthetic(c, "jpeg/decode", "1024x1024", encoded, jpeg_bytes);
}

fn bmp(c: &mut Criterion) {
    fixtures(
        c,
        "bmp/decode",
        bmp_bytes,
        &[
            ("rgb24", "bmp-rgb24.bmp"),
            ("rgba32", "bmp-rgba32.bmp"),
            ("palette8", "bmp-palette8.bmp"),
        ],
    );
    let encoded = BmpEncoder
        .encode(&synthetic_image(DECODE_SIZE), &EncodeOptions::default())
        .expect("bmp encode");
    synthetic(c, "bmp/decode", "1024x1024", encoded, bmp_bytes);
}

fn gif(c: &mut Criterion) {
    fixtures(
        c,
        "gif/decode",
        gif_bytes,
        &[
            ("static", "gif87a-static.gif"),
            ("animated", "gif-animated.gif"),
            ("interlaced", "gif89a-interlaced.gif"),
            ("transparent", "gif89a-transparent.gif"),
        ],
    );
    let encoded = GifEncoder
        .encode(&synthetic_image(DECODE_SIZE), &EncodeOptions::default())
        .expect("gif encode");
    synthetic(c, "gif/decode", "1024x1024", encoded, gif_bytes);
}

fn tiff(c: &mut Criterion) {
    fixtures(
        c,
        "tiff/decode",
        tiff_bytes,
        &[
            ("rgb8-lzw", "tiff-rgb8-lzw.tif"),
            ("rgb8-deflate", "tiff-rgb8-deflate.tif"),
            ("rgb8-none", "tiff-rgb8-none.tif"),
            ("palette8", "tiff-palette8-none.tif"),
        ],
    );
    let encoded = TiffEncoder
        .encode(&synthetic_image(DECODE_SIZE), &EncodeOptions::default())
        .expect("tiff encode");
    synthetic(c, "tiff/decode", "1024x1024", encoded, tiff_bytes);
}

criterion_group!(decode, png, webp, jpeg, bmp, gif, tiff);
criterion_main!(decode);
