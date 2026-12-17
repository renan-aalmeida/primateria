#![deny(unsafe_code)]
//! Mean encode throughput, pixels/s, per format.
//!
//! Fixture inputs are decoded once in setup so the measured work is encode only;
//! `black_box` wraps both the input object and the returned byte vector so LLVM
//! cannot fold the work away.
use std::time::Duration;

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use primateria_benches::{
    fixture, pixel_count, synthetic_image, ENCODE_SIZE, SMALL_SIZE, WEBP_ENCODE_SIZE,
};
use primateria_core::{DecodeContext, Decoder, EncodeOptions, Encoder, Limits, Object};
use primateria_format_bmp::{BmpDecoder, BmpEncoder};
use primateria_format_gif::{GifDecoder, GifEncoder};
use primateria_format_jpeg::{JpegDecoder, JpegEncoder};
use primateria_format_png::PngEncoder;
use primateria_format_tiff::{TiffDecoder, TiffEncoder};
use primateria_format_webp::{WebpDecoder, WebpEncoder};

/// Fixture benches: 50 samples, 1 s warm-up, 5 s measurement.
fn fixtures(
    c: &mut Criterion,
    group_id: &str,
    decode: fn(&[u8]) -> Object,
    encode: fn(&Object) -> Vec<u8>,
    inputs: &[(&str, &str)],
) {
    let mut group = c.benchmark_group(group_id);
    group
        .sample_size(50)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(5));
    for &(id, file) in inputs {
        let bytes = fixture(file);
        let object = decode(&bytes);
        let pixels = pixel_count(&object);
        eprintln!("{group_id}/{id}: {} bytes, {pixels} px", bytes.len());
        group.throughput(Throughput::Elements(pixels));
        group.bench_function(id, |b| b.iter(|| black_box(encode(black_box(&object)))));
    }
    group.finish();
}

/// Synthetic benches: 20 samples, 2 s warm-up, 10 s measurement.
fn synthetic(
    c: &mut Criterion,
    group_id: &str,
    id: &str,
    object: &Object,
    encode: fn(&Object) -> Vec<u8>,
) {
    let pixels = pixel_count(object);
    let mut group = c.benchmark_group(group_id);
    group
        .sample_size(20)
        .warm_up_time(Duration::from_secs(2))
        .measurement_time(Duration::from_secs(10));
    group.throughput(Throughput::Elements(pixels));
    eprintln!("{group_id}/{id}: {pixels} px");
    group.bench_function(id, |b| b.iter(|| black_box(encode(black_box(object)))));
    group.finish();
}

fn png_encode(object: &Object) -> Vec<u8> {
    PngEncoder
        .encode(object, &EncodeOptions::default())
        .expect("png encode")
}

fn webp_encode(object: &Object) -> Vec<u8> {
    WebpEncoder
        .encode(object, &EncodeOptions::default())
        .expect("webp encode")
}

fn jpeg_encode(object: &Object) -> Vec<u8> {
    JpegEncoder
        .encode(object, &EncodeOptions::default())
        .expect("jpeg encode")
}

fn bmp_encode(object: &Object) -> Vec<u8> {
    BmpEncoder
        .encode(object, &EncodeOptions::default())
        .expect("bmp encode")
}

fn gif_encode(object: &Object) -> Vec<u8> {
    GifEncoder
        .encode(object, &EncodeOptions::default())
        .expect("gif encode")
}

fn tiff_encode(object: &Object) -> Vec<u8> {
    TiffEncoder
        .encode(object, &EncodeOptions::default())
        .expect("tiff encode")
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
    let small = synthetic_image(SMALL_SIZE);
    synthetic(c, "png/encode", "64x64", &small, png_encode);
    let full = synthetic_image(ENCODE_SIZE);
    synthetic(c, "png/encode", "1024x1024", &full, png_encode);
}

fn webp(c: &mut Criterion) {
    fixtures(
        c,
        "webp/encode",
        webp_bytes,
        webp_encode,
        &[("lossless", "lossless.webp"), ("palette", "palette.webp")],
    );
    let object = synthetic_image(WEBP_ENCODE_SIZE);
    synthetic(c, "webp/encode", "512x512", &object, webp_encode);
}

fn jpeg(c: &mut Criterion) {
    fixtures(
        c,
        "jpeg/encode",
        jpeg_bytes,
        jpeg_encode,
        &[
            ("baseline-444", "baseline-444.jpg"),
            ("baseline-420", "baseline-420.jpg"),
            ("gray", "gray.jpg"),
        ],
    );
    let object = synthetic_image(ENCODE_SIZE);
    synthetic(c, "jpeg/encode", "1024x1024", &object, jpeg_encode);
}

fn bmp(c: &mut Criterion) {
    fixtures(
        c,
        "bmp/encode",
        bmp_bytes,
        bmp_encode,
        &[
            ("rgb24", "bmp-rgb24.bmp"),
            ("rgba32", "bmp-rgba32.bmp"),
            ("palette8", "bmp-palette8.bmp"),
        ],
    );
    let object = synthetic_image(ENCODE_SIZE);
    synthetic(c, "bmp/encode", "1024x1024", &object, bmp_encode);
}

fn gif(c: &mut Criterion) {
    fixtures(
        c,
        "gif/encode",
        gif_bytes,
        gif_encode,
        &[
            ("static", "gif87a-static.gif"),
            ("animated", "gif-animated.gif"),
            ("interlaced", "gif89a-interlaced.gif"),
            ("transparent", "gif89a-transparent.gif"),
        ],
    );
    let object = synthetic_image(ENCODE_SIZE);
    synthetic(c, "gif/encode", "1024x1024", &object, gif_encode);
}

fn tiff(c: &mut Criterion) {
    fixtures(
        c,
        "tiff/encode",
        tiff_bytes,
        tiff_encode,
        &[
            ("rgb8-lzw", "tiff-rgb8-lzw.tif"),
            ("rgb8-deflate", "tiff-rgb8-deflate.tif"),
            ("rgb8-none", "tiff-rgb8-none.tif"),
            ("palette8", "tiff-palette8-none.tif"),
        ],
    );
    let object = synthetic_image(ENCODE_SIZE);
    synthetic(c, "tiff/encode", "1024x1024", &object, tiff_encode);
}

criterion_group!(encode, png, webp, jpeg, bmp, gif, tiff);
criterion_main!(encode);
