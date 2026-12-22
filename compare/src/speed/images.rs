//! Speed rows for the images class: Primateria against `image` 0.25, `resvg` for
//! SVG and `icns` for ICNS. Pillow and libheif, the C references, are in
//! `py/pillow_bench.py` with the same cases.
//!
//! Decode: every file in `inputs/images/`. Encode: kodim23 and large, each
//! library from its own decoding of the `.png`. Before timing, the decode note
//! compares the two decodes in RGBA8 and each encode note says whether that
//! library's output decodes (with `image`) back to the source pixels.

use std::io::Cursor;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, ImageResult, RgbaImage};
use primateria::{EncodeOptions, FormatId, Limits, Object, PixelFormat, Registry};
use resvg::{tiny_skia, usvg};

use crate::{measure, read_input, Measurement, Row};

const INPUTS: [&str; 4] = ["kodim01", "kodim05", "kodim23", "large"];

/// File suffix in `inputs/images/`, and whether both decodes must match exactly.
const FILES: [(&str, bool); 10] = [
    ("png", true),
    ("jpg", false),
    ("lossy.webp", false),
    ("lossless.webp", true),
    ("bmp", true),
    ("gif", true),
    ("tif", true),
    ("qoi", true),
    ("tga", true),
    ("ppm", true),
];

/// Format, lossless, then what Primateria's and `image`'s defaults do where they differ.
const ENCODES: [(&str, bool, &str, &str); 8] = [
    (
        "png",
        true,
        "zlib level 6, one probe if smooth / adaptive filter / smallest colour type",
        "fast deflate / adaptive filter",
    ),
    ("jpeg", false, "q90 4:4:4", "q90 4:2:2"),
    ("webp", true, "lossless / subtract green + predictor", "lossless"),
    ("bmp", true, "32 bpp", "24 bpp"),
    ("tiff", true, "uncompressed / RGBA", "uncompressed"),
    ("qoi", true, "", ""),
    ("tga", true, "uncompressed", "RLE"),
    ("pnm", true, "P6", "P7 PAM"),
];

/// Measures every images case; `quick` only checks that the code runs.
pub fn run(quick: bool) -> Vec<Row> {
    let reg = primateria::registry();
    let mut rows = Vec::new();
    for name in INPUTS {
        for (suffix, lossless) in FILES {
            rows.extend(decode(&reg, name, suffix, lossless, quick));
        }
    }
    for name in ["kodim23", "large"] {
        rows.extend(encode(&reg, name, quick));
        rows.push(encode_lossy_webp(&reg, name, quick));
    }
    rows.extend(INPUTS.map(|name| decode_heic(&reg, name, quick)));
    rows.extend(svg(&reg, quick));
    rows.extend(icns(&reg, quick));
    rows
}

/// One side of a case that is not between Primateria and `image`.
fn side(ids: [&str; 3], size: usize, px: u64, lib: &str, m: &Measurement) -> Row {
    let [format, op, input] = ids;
    Row::new("image", format, op, input, size, px, "px", lib, m)
}

/// Against libheif, in `py/pillow_bench.py`.
fn decode_heic(reg: &Registry, name: &str, quick: bool) -> Row {
    let bytes = read_input(&format!("images/{name}.heic"));
    let decode = || reg.decode_from(&bytes, FormatId::Heic, &Limits::default());
    let px = pixels(&decode().expect("primateria decodes the heic"));
    let m = measure(quick, decode);
    side(["heic", "decode", name], bytes.len(), px, "primateria", &m)
}

/// Against libwebp, in `py/pillow_bench.py`: `image` writes lossless files only.
fn encode_lossy_webp(reg: &Registry, name: &str, quick: bool) -> Row {
    let png = read_input(&format!("images/{name}.png"));
    let source = reg
        .decode_from(&png, FormatId::Png, &Limits::default())
        .expect("primateria decodes the png source");
    let encoder = reg.encoder(FormatId::Webp).expect("webp encoder");
    let opts = EncodeOptions::default().with_quality(80);
    let out = encoder.encode(&source, &opts).expect("lossy webp");
    let m = measure(quick, || encoder.encode(&source, &opts));
    let ids = ["webp", "encode", &format!("{name}.lossy")];
    side(ids, out.len(), pixels(&source), "primateria", &m)
        .note(format!("primateria: q80 / {} bytes", out.len()))
}

fn svg(reg: &Registry, quick: bool) -> Vec<Row> {
    let bytes = read_input("images/drawing.svg");
    let ours = || reg.decode_from(&bytes, FormatId::Svg, &Limits::default());
    let theirs = || {
        let tree = usvg::Tree::from_data(
            &bytes,
            &usvg::Options::default(),
            &usvg::Resolvers::default(),
        )
        .unwrap();
        let size = tree.size().to_int_size();
        let mut pixmap = tiny_skia::Pixmap::new(size.width(), size.height()).unwrap();
        resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
        pixmap
    };
    let (image, pixmap) = (ours().expect("primateria draws the svg"), theirs());
    // The background is opaque, so premultiplied is the same as not.
    let drawn = RgbaImage::from_raw(pixmap.width(), pixmap.height(), pixmap.data().to_vec());
    let note = equality(&primateria_rgba(&image), &drawn.unwrap(), false);
    let (ids, px) = (["svg", "decode", "drawing"], pixels(&image));
    let m = measure(quick, ours);
    let first = side(ids, bytes.len(), px, "primateria", &m).note(note);
    let m = measure(quick, theirs);
    vec![first, side(ids, bytes.len(), px, "resvg", &m)]
}

/// The largest picture of an icon, and an icon of one picture.
fn icns(reg: &Registry, quick: bool) -> Vec<Row> {
    let bytes = read_input("images/icon.icns");
    let ours = || reg.decode_from(&bytes, FormatId::Icns, &Limits::default());
    let read = |bytes: &[u8]| {
        let family = icns::IconFamily::read(bytes).unwrap();
        let largest = |kind: &icns::IconType| kind.pixel_width();
        let kind = family.available_icons().into_iter().max_by_key(largest);
        family.get_icon_with_type(kind.unwrap()).unwrap()
    };
    let write = |image: &icns::Image| {
        let (mut family, mut out) = (icns::IconFamily::new(), Vec::new());
        family.add_icon(image).unwrap();
        family.write(&mut out).unwrap();
        out
    };
    let rgba = |image: &icns::Image| {
        let rgba = image.convert_to(icns::PixelFormat::RGBA);
        RgbaImage::from_raw(image.width(), image.height(), rgba.into_data().into_vec()).unwrap()
    };
    let (object, image) = (ours().expect("primateria decodes the icon"), read(&bytes));
    let px = pixels(&object);
    let source = primateria_rgba(&object);
    let ids = ["icns", "decode", "icon"];
    let m = measure(quick, ours);
    let note = equality(&source, &rgba(&image), true);
    let mut rows = vec![side(ids, bytes.len(), px, "primateria", &m).note(note)];
    let m = measure(quick, || read(&bytes));
    rows.push(side(ids, bytes.len(), px, "icns", &m));

    let ids = ["icns", "encode", "icon"];
    let encoder = reg.encoder(FormatId::Icns).expect("icns encoder");
    let encode = || encoder.encode(&object, &EncodeOptions::default());
    let out = encode().expect("icon");
    let check = |lib: &str, out: &[u8]| {
        format!(
            "{lib}: round trip {}",
            equality(&rgba(&read(out)), &source, true)
        )
    };
    let m = measure(quick, encode);
    rows.push(side(ids, out.len(), px, "primateria", &m).note(check("primateria", &out)));
    let out = write(&image);
    let m = measure(quick, || write(&image));
    rows.push(side(ids, out.len(), px, "icns", &m).note(check("icns", &out)));
    rows
}

fn pixels(object: &Object) -> u64 {
    object.as_image().expect("image").buffer.pixel_count()
}

/// Primateria and `image` ids for an extension such as "jpg" or "jpeg".
fn ids(ext: &str) -> (FormatId, ImageFormat) {
    let id = FormatId::from_name(ext).expect("primateria format");
    (id, ImageFormat::from_extension(ext).expect("image format"))
}

fn decode(reg: &Registry, name: &str, suffix: &str, lossless: bool, quick: bool) -> Vec<Row> {
    let bytes = read_input(&format!("images/{name}.{suffix}"));
    // "lossy.webp" → input "kodim23.lossy", so both WebP files get their own row.
    let (input, ext) = match suffix.rsplit_once('.') {
        Some((kind, ext)) => (format!("{name}.{kind}"), ext),
        None => (name.to_string(), suffix),
    };
    let (id, fmt) = ids(ext);
    let limits = Limits::default();
    let primateria = reg.decode_from(&bytes, id, &limits);
    let theirs = image::load_from_memory_with_format(&bytes, fmt);
    let note = match (&primateria, &theirs) {
        (Ok(obj), Ok(img)) => equality(&primateria_rgba(obj), &img.to_rgba8(), lossless),
        (Err(e), _) => format!("primateria error: {e}"),
        (_, Err(e)) => format!("image error: {e}"),
    };
    if note != "exact" && !note.starts_with("max diff") {
        eprintln!("decode {name}.{suffix}: {note}");
    }
    let row = |lib: &str, px: u64, m: &Measurement| {
        Row::new(
            "image",
            id.as_str(),
            "decode",
            &input,
            bytes.len(),
            px,
            "px",
            lib,
            m,
        )
    };
    let mut rows = Vec::new();
    if let Ok(obj) = &primateria {
        let px = obj.as_image().expect("image").buffer.pixel_count();
        let m = measure(quick, || reg.decode_from(&bytes, id, &limits));
        rows.push(row("primateria", px, &m).note(&note));
    }
    if let Ok(img) = &theirs {
        let px = u64::from(img.width()) * u64::from(img.height());
        let m = measure(quick, || image::load_from_memory_with_format(&bytes, fmt));
        // The note goes on the first row of the pair: the Primateria one unless Primateria failed.
        let note = if primateria.is_err() { note.as_str() } else { "" };
        rows.push(row("image", px, &m).note(note));
    }
    rows
}

fn encode(reg: &Registry, name: &str, quick: bool) -> Vec<Row> {
    let bytes = read_input(&format!("images/{name}.png"));
    let obj = reg
        .decode_from(&bytes, FormatId::Png, &Limits::default())
        .expect("primateria decodes the png source");
    let img = image::load_from_memory_with_format(&bytes, ImageFormat::Png)
        .expect("image decodes the png source");
    let source = img.to_rgba8();
    let px = u64::from(img.width()) * u64::from(img.height());
    let mut rows = Vec::new();
    for (ext, lossless, primateria_setting, image_setting) in ENCODES {
        let (id, fmt) = ids(ext);
        // A quality makes a WebP lossy.
        let opts = match lossless {
            true => EncodeOptions::default(),
            false => EncodeOptions::default().with_quality(90),
        };
        let enc = reg.encoder(id).expect("primateria encoder");
        let outputs = [
            (
                "primateria",
                enc.encode(&obj, &opts).map_err(|e| e.to_string()),
                primateria_setting,
            ),
            (
                "image",
                image_encode(&img, fmt).map_err(|e| e.to_string()),
                image_setting,
            ),
        ];
        for (lib, out, setting) in outputs {
            let out = match out {
                Ok(out) => out,
                Err(e) => {
                    eprintln!("encode {ext} {name}: {lib} error: {e}");
                    continue;
                }
            };
            let check = if lossless {
                round_trip(&out, fmt, &source)
            } else {
                String::new()
            };
            if lossless && check != "round trip exact" {
                eprintln!("encode {ext} {name}: {lib} {check}");
            }
            let m = if lib == "primateria" {
                measure(quick, || enc.encode(&obj, &opts))
            } else {
                measure(quick, || image_encode(&img, fmt))
            };
            // Lib-prefixed: the report joins the notes of every lib in one cell.
            let parts: Vec<&str> = [check.as_str(), setting]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            let note = format!("{lib}: {}", parts.join(" / "));
            rows.push(
                Row::new("image", ext, "encode", name, out.len(), px, "px", lib, &m).note(note),
            );
        }
    }
    rows
}

/// `img` with `image`'s default encoder for `fmt`, except JPEG at quality 90.
fn image_encode(img: &DynamicImage, fmt: ImageFormat) -> ImageResult<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    if fmt == ImageFormat::Jpeg {
        img.write_with_encoder(JpegEncoder::new_with_quality(&mut out, 90))?;
    } else {
        img.write_to(&mut out, fmt)?;
    }
    Ok(out.into_inner())
}

fn primateria_rgba(obj: &Object) -> RgbaImage {
    let buffer = &obj.as_image().expect("image").buffer;
    let rgba = buffer
        .to_format(PixelFormat::Rgba8)
        .expect("rgba8")
        .into_owned();
    RgbaImage::from_raw(buffer.width, buffer.height, rgba.data).expect("rgba8 size")
}

/// "round trip exact", or how `out` decoded by `image` differs from `source`.
fn round_trip(out: &[u8], fmt: ImageFormat, source: &RgbaImage) -> String {
    match image::load_from_memory_with_format(out, fmt) {
        Ok(back) => format!("round trip {}", equality(&back.to_rgba8(), source, true)),
        Err(e) => format!("round trip error: {e}"),
    }
}

/// "exact", or the max and mean absolute channel difference; prefixed
/// "MISMATCH" when the pair should have been `lossless`.
fn equality(a: &RgbaImage, b: &RgbaImage, lossless: bool) -> String {
    if a.dimensions() != b.dimensions() {
        return format!("MISMATCH size {:?} vs {:?}", a.dimensions(), b.dimensions());
    }
    let (mut max, mut sum) = (0u8, 0u64);
    for (x, y) in a.as_raw().iter().zip(b.as_raw()) {
        let d = x.abs_diff(*y);
        max = max.max(d);
        sum += u64::from(d);
    }
    let diff = format!(
        "max diff {max} mean {:.3}",
        sum as f64 / a.as_raw().len() as f64
    );
    match (lossless, max) {
        (true, 0) => "exact".into(),
        (true, _) => format!("MISMATCH {diff}"),
        (false, _) => diff,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equality_says_exact_mismatch_or_lossy_diff() {
        let a = RgbaImage::from_raw(2, 1, vec![0, 0, 0, 255, 10, 10, 10, 255]).unwrap();
        let mut b = a.clone();
        b.as_mut()[4] = 14; // one channel off by 4: mean 4 / 8 channels
        assert_eq!(equality(&a, &a, true), "exact");
        assert_eq!(equality(&a, &b, true), "MISMATCH max diff 4 mean 0.500");
        assert_eq!(equality(&a, &b, false), "max diff 4 mean 0.500");
        assert_eq!(
            equality(&a, &RgbaImage::new(1, 1), true),
            "MISMATCH size (2, 1) vs (1, 1)"
        );
    }
}
