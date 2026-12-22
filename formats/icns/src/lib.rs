#![deny(unsafe_code)]
//! Primateria ICNS crate: icons of macOS (`.icns`).
//!
//! The file holds the same icon in many sizes, each a PNG, a JPEG 2000, or
//! pixels in a run-length code of its own. Decoding gives the largest one that
//! can be read; encoding writes one, as a PNG.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, FormatId, Image,
    ImageBuffer, Limits, Object, PixelFormat, Probe, Result,
};
use primateria_format_png::PngEncoder;

const MAGIC: &[u8] = b"icns";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const CUT: Error = Error::Corrupt("icns: truncated data");

/// The types that hold a PNG or JPEG 2000 file and their size. `@2x` types
/// come last: they are the same size as others, for screens with more pixels.
const FILES: [([u8; 4], u32); 14] = [
    (*b"icp4", 16),
    (*b"icp5", 32),
    (*b"icp6", 64),
    (*b"ic07", 128),
    (*b"ic08", 256),
    (*b"ic09", 512),
    (*b"ic10", 1024),
    (*b"ic11", 32),
    (*b"ic12", 64),
    (*b"ic13", 256),
    (*b"ic14", 512),
    // These may also hold compressed ARGB pixels.
    (*b"ic04", 16),
    (*b"ic05", 32),
    (*b"icsb", 18),
];

/// The types with compressed RGB pixels, their size and the type of their
/// mask.
const PIXELS: [([u8; 4], u32, [u8; 4]); 4] = [
    (*b"is32", 16, *b"s8mk"),
    (*b"il32", 32, *b"l8mk"),
    (*b"ih32", 48, *b"h8mk"),
    (*b"it32", 128, *b"t8mk"),
];

#[derive(Debug, Default, Clone, Copy)]
pub struct IcnsProbe;

impl Probe for IcnsProbe {
    /// `Certain` for `icns` and a length of 8 bytes or more.
    fn probe(&self, input: &[u8]) -> Confidence {
        match input.split_first_chunk::<8>() {
            Some((head, _)) if head.starts_with(MAGIC) && be32(&head[4..]) >= 8 => {
                Confidence::Certain
            }
            _ => Confidence::No,
        }
    }
}

/// Decodes the largest icon of the file, into `Rgba8` unless it is a PNG of
/// another kind. Of two of one size, the first.
///
/// Errors: `Corrupt` for a cut file or one without icons; `UnsupportedFeature`
/// when every icon is a JPEG 2000 or has fewer than 256 colours, as before Mac
/// OS 8.5; those of the registered PNG decoder, and core's limits.
#[derive(Debug, Default, Clone, Copy)]
pub struct IcnsDecoder;

impl Decoder for IcnsDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        ctx.limits().check_input_len(input.len())?;
        let entries = entries(input)?;
        let mut best: Option<(u32, Icon<'a>)> = None;
        for &(kind, data) in &entries {
            let Some((size, icon)) = icon(kind, data, &entries) else {
                continue;
            };
            if best.as_ref().is_none_or(|(largest, _)| size > *largest) {
                best = Some((size, icon));
            }
        }
        match best {
            Some((_, Icon::Png(data))) => ctx.decode_nested(FormatId::Png, data),
            Some((size, Icon::Argb(data))) => pixels(size, data, None, ctx.limits()),
            Some((size, Icon::Rgb(data, mask))) => pixels(size, data, Some(mask), ctx.limits()),
            None if entries.is_empty() => Err(Error::Corrupt("icns: no icons")),
            None => Err(Error::UnsupportedFeature(
                "icns: JPEG 2000 or old icon types",
            )),
        }
    }
}

enum Icon<'a> {
    Png(&'a [u8]),
    Argb(&'a [u8]),
    /// The colours, and the opacity when the file has it.
    Rgb(&'a [u8], Option<&'a [u8]>),
}

type Entry<'a> = ([u8; 4], &'a [u8]);

fn entries(input: &[u8]) -> Result<Vec<Entry<'_>>> {
    let (head, mut rest) = input.split_first_chunk::<8>().ok_or(CUT)?;
    if !head.starts_with(MAGIC) {
        return Err(Error::Corrupt("icns: bad signature"));
    }
    let len = (be32(&head[4..]) as usize).checked_sub(8).ok_or(CUT)?;
    rest = rest.get(..len).ok_or(CUT)?;
    let mut entries = Vec::new();
    while let Some((head, tail)) = rest.split_first_chunk::<8>() {
        let len = (be32(&head[4..]) as usize).checked_sub(8).ok_or(CUT)?;
        let (data, tail) = tail.split_at_checked(len).ok_or(CUT)?;
        entries.push(([head[0], head[1], head[2], head[3]], data));
        rest = tail;
    }
    Ok(entries)
}

/// The icon in an entry and its size, if it is one that can be read.
fn icon<'a>(kind: [u8; 4], data: &'a [u8], entries: &[Entry<'a>]) -> Option<(u32, Icon<'a>)> {
    if let Some((_, size)) = FILES.iter().find(|(k, _)| *k == kind) {
        if data.starts_with(PNG) {
            return Some((*size, Icon::Png(data)));
        }
        return Some((*size, Icon::Argb(data.strip_prefix(b"ARGB")?)));
    }
    let (_, size, mask) = PIXELS.iter().find(|(k, _, _)| *k == kind)?;
    let mask = entries
        .iter()
        .find(|(k, _)| k == mask)
        .map(|(_, data)| *data);
    // The largest type starts with four bytes of zero.
    let data = if kind == *b"it32" {
        data.get(4..)?
    } else {
        data
    };
    Some((*size, Icon::Rgb(data, mask)))
}

/// Channel after channel, each run-length coded: alpha first without `mask`,
/// or else red, green and blue alone.
fn pixels(
    size: u32,
    data: &[u8],
    mask: Option<Option<&[u8]>>,
    limits: &Limits,
) -> Result<Object<'static>> {
    limits.check_dimensions(size, size)?;
    let count = (size * size) as usize;
    let order: &[usize] = if mask.is_some() {
        &[0, 1, 2]
    } else {
        &[3, 0, 1, 2]
    };
    // Not compressed, with or without a byte of nothing before each pixel.
    let plain = [3, 4]
        .into_iter()
        .find(|n| mask.is_some() && data.len() == count * n);
    let mut rgba = vec![255u8; count * 4];
    if let Some(size) = plain {
        for (pixel, from) in rgba.chunks_exact_mut(4).zip(data.chunks_exact(size)) {
            pixel[..3].copy_from_slice(&from[size - 3..]);
        }
    } else {
        let channels = unpack(data, count * order.len())?;
        for (channel, &at) in channels.chunks_exact(count).zip(order) {
            for (pixel, value) in rgba.chunks_exact_mut(4).zip(channel) {
                pixel[at] = *value;
            }
        }
    }
    if let Some(Some(mask)) = mask {
        let mask = mask.get(..count).ok_or(CUT)?;
        for (pixel, value) in rgba.chunks_exact_mut(4).zip(mask) {
            pixel[3] = *value;
        }
    }
    Ok(Object::Image(Image::new(ImageBuffer::rgba8(
        size, size, rgba,
    )?)))
}

/// `n < 128`: `n + 1` bytes follow; otherwise the next byte, `n - 125` times.
fn unpack(mut data: &[u8], len: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        let (&n, rest) = data.split_first().ok_or(CUT)?;
        if n < 128 {
            let (bytes, rest) = rest.split_at_checked(usize::from(n) + 1).ok_or(CUT)?;
            out.extend_from_slice(bytes);
            data = rest;
        } else {
            let (&byte, rest) = rest.split_first().ok_or(CUT)?;
            out.resize(out.len() + usize::from(n) - 125, byte);
            data = rest;
        }
    }
    out.truncate(len);
    Ok(out)
}

/// Writes a file with one icon, as an RGBA PNG without metadata.
///
/// Errors: `ClassMismatch` for a non-image `Object`; `UnsupportedFeature` for
/// a size icons do not have: they are square, of 16, 32, 64, 128, 256, 512 or
/// 1024 pixels.
#[derive(Debug, Default, Clone, Copy)]
pub struct IcnsEncoder;

impl Encoder for IcnsEncoder {
    fn encode(&self, obj: &Object, opts: &EncodeOptions) -> Result<Vec<u8>> {
        let buffer = &obj.image()?.buffer;
        let fits = |(_, size): &&([u8; 4], u32)| *size == buffer.width && *size == buffer.height;
        let (kind, _) = FILES[..7]
            .iter()
            .find(fits)
            .ok_or(Error::UnsupportedFeature(
                "icns: only square images of 16, 32, 64, 128, 256, 512 or 1024 pixels",
            ))?;
        let image = Image::new(buffer.to_format(PixelFormat::Rgba8)?.into_owned());
        let png = PngEncoder.encode(&Object::Image(image), opts)?;
        let len = u32::try_from(png.len() + 16).map_err(|_| Error::LimitExceeded("icns: size"))?;
        let mut out = Vec::with_capacity(png.len() + 16);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(&(len - 8).to_be_bytes());
        out.extend_from_slice(&png);
        Ok(out)
    }
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}
