use std::ffi::OsStr;
use std::path::Path;

use primateria::{
    Class, Document, EncodeOptions, Error, FormatId, Limits, Object, Registry, Result, Samples,
    Value,
};

use crate::args::Command;

/// Returns the process exit code for success paths (0), or the error to report (exit 1).
pub(crate) fn run(command: Command, registry: &Registry) -> Result<u8> {
    match command {
        Command::Convert {
            input,
            output,
            from,
            to,
            options,
            sheet,
        } => {
            let target = to
                .or_else(|| extension_format(&output))
                .ok_or(Error::UnsupportedFormat)?;
            let bytes = std::fs::read(&input)?;
            let source = from.or_else(|| registry.detect(&bytes, extension_format(&input)));
            if lacks_patented(registry, source, &input) {
                return Ok(1);
            }
            let source = source.ok_or(Error::UnsupportedFormat)?;
            let has_tables = source.class() == Class::Document && target.class() == Class::Data;
            let converted = if has_tables || matches!(source, FormatId::Xlsx | FormatId::Ods) {
                match workbook(registry, &bytes, source, target, &options, sheet.as_deref())? {
                    Some(converted) => converted,
                    None => return Ok(1),
                }
            } else if sheet.is_some() {
                return Err(Error::InvalidOption(
                    "--sheet applies to XLSX and ODS input, and to documents that become data",
                ));
            } else {
                let limits = Limits::default();
                let (converted, more) =
                    registry.convert_reporting(&bytes, source, target, &limits, &options)?;
                if more {
                    let (input, output) = (input.display(), output.display());
                    eprintln!("warning: {output} does not have all the pictures of {input}");
                }
                converted
            };
            std::fs::write(&output, &converted)?;
            Ok(0)
        }
        Command::Probe { input } => {
            let bytes = std::fs::read(&input)?;
            match registry.detect(&bytes, extension_format(&input)) {
                Some(format) => {
                    println!("{format}");
                    Ok(0)
                }
                None => {
                    eprintln!("unknown: {}", input.display());
                    Ok(1)
                }
            }
        }
        Command::Info { input } => {
            let bytes = std::fs::read(&input)?;
            let source = registry.detect(&bytes, extension_format(&input));
            if lacks_patented(registry, source, &input) {
                return Ok(1);
            }
            let Some(format) = source else {
                eprintln!("unknown: {}", input.display());
                return Ok(1);
            };
            let object = registry.decode_from(&bytes, format, &Limits::default())?;
            print!("{}", describe(format, &object));
            Ok(0)
        }
        Command::Formats => {
            for format in registry.formats() {
                println!("{format}\t{}", format.class());
            }
            Ok(0)
        }
    }
}

/// Whether `input` is of a format that this build does not read because of
/// patents, as by default. Says how to get one that does.
fn lacks_patented(registry: &Registry, source: Option<FormatId>, input: &Path) -> bool {
    let format = source.or_else(|| extension_format(input));
    let (format, why) = match format {
        Some(FormatId::Heic) => (FormatId::Heic, "HEIC, whose codec is patented"),
        Some(FormatId::Avif) => (
            FormatId::Avif,
            "AVIF, on whose codec some companies claim patents",
        ),
        _ => return false,
    };
    let lacks = registry.decoder(format).is_none();
    if lacks {
        eprintln!("error: this prima was built without {why}");
        eprintln!("hint: cargo install primateria-cli --features {format}");
    }
    lacks
}

/// A workbook converted, or the tables of a document: `sheet` picks one of several
/// sheets or tables, by name or else by number from 1. Without it, a target that cannot
/// hold several gets a hint naming them. `None` when an error was printed here, as it
/// names sheets, which the library's errors cannot.
fn workbook(
    registry: &Registry,
    bytes: &[u8],
    source: FormatId,
    target: FormatId,
    options: &EncodeOptions,
    sheet: Option<&str>,
) -> Result<Option<Vec<u8>>> {
    options.validate()?;
    if !source.converts_to(target) {
        return Err(Error::ClassMismatch {
            from: source.class(),
            to: target.class(),
        });
    }
    let limits = Limits::default();
    let (mut whole, mut part) = ("workbook", "sheet");
    let object = match registry.decode_from(bytes, source, &limits)? {
        Object::Document(document) => {
            (whole, part) = ("document", "table");
            // Who picks one table knows that the rest stays out.
            match document.to_data(options.tables_only() || sheet.is_some(), &limits) {
                Err(error @ Error::WouldLoseData(_)) => {
                    eprintln!("error: {error}");
                    eprintln!("hint: --tables converts the tables and leaves the rest out");
                    return Ok(None);
                }
                data => Object::Data(data?),
            }
        }
        object => object,
    };
    let names: Vec<String> = match &object {
        Object::Data(Value::Map(sheets)) => {
            sheets.iter().map(|(name, _)| format!("{name:?}")).collect()
        }
        _ => Vec::new(),
    };
    let object = match (sheet, object) {
        (None, object) => object,
        (Some(wanted), Object::Data(Value::Map(sheets))) => {
            let at = sheets
                .iter()
                .position(|(name, _)| name == wanted)
                .or_else(|| {
                    wanted
                        .parse::<usize>()
                        .ok()
                        .filter(|n| (1..=sheets.len()).contains(n))
                        .map(|n| n - 1)
                });
            match at.and_then(|at| sheets.into_iter().nth(at)) {
                Some((_, rows)) => Object::Data(rows),
                None => {
                    eprintln!("error: no {part} {wanted:?} in this {whole}");
                    eprintln!(
                        "hint: its {part}s are {}; --sheet takes a name or a number from 1",
                        names.join(", ")
                    );
                    return Ok(None);
                }
            }
        }
        // One sheet of values, or one table, is its rows alone.
        (Some("1"), object) => object,
        (Some(_), _) => {
            eprintln!("error: this {whole} has one {part} with values");
            eprintln!("hint: --sheet 1 picks it, or leave --sheet out");
            return Ok(None);
        }
    };
    let encoder = registry.encoder(target).ok_or(Error::UnsupportedFormat)?;
    let object = match object {
        Object::Data(data) if target.class() == Class::Document => {
            Document::from_data(&data).map(Object::Document)
        }
        object => Ok(object),
    };
    match object.and_then(|object| encoder.encode(&object, options)) {
        Ok(converted) => Ok(Some(converted)),
        Err(error @ Error::WouldLoseData(_)) if sheet.is_none() && !names.is_empty() => {
            eprintln!("error: {error}");
            eprintln!(
                "hint: the {whole} has {} {part}s: {}; pick one with --sheet <name|number>",
                names.len(),
                names.join(", ")
            );
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// `prima info`: one `name: value` line for the format and class, then what
/// the class has. Images keep their stored pixels, so `size` is as stored and
/// `orientation` says how to turn them upright.
fn describe(format: FormatId, object: &Object<'_>) -> String {
    let none = || "none".to_string();
    let mut lines = vec![
        format!("format: {format}"),
        format!("class: {}", format.class()),
    ];
    match object {
        Object::Image(image) => {
            let (buffer, meta) = (&image.buffer, &image.meta);
            // One decimal: PNG and BMP store whole pixels per metre, so 150 dpi
            // comes back as 150.0124.
            let dpi = |value: f32| (value * 10.0).round() / 10.0;
            lines.extend([
                format!("size: {}x{}", buffer.width, buffer.height),
                format!("pixel format: {:?}", buffer.format),
                format!(
                    "orientation: {}",
                    meta.orientation
                        .map_or_else(none, |value| value.to_string())
                ),
                format!(
                    "dpi: {}",
                    meta.dpi
                        .map_or_else(none, |(x, y)| format!("{} x {}", dpi(x), dpi(y)))
                ),
                format!(
                    "icc: {}",
                    meta.icc.as_ref().map_or_else(none, |icc| {
                        let space = meta.icc_colour_space().unwrap_or(*b"????");
                        format!(
                            "{} bytes, {}",
                            icc.len(),
                            String::from_utf8_lossy(&space).trim()
                        )
                    })
                ),
                format!(
                    "exif: {}",
                    meta.exif
                        .as_ref()
                        .map_or_else(none, |exif| format!("{} bytes", exif.len()))
                ),
            ]);
        }
        Object::Audio(audio) => {
            let buffer = &audio.buffer;
            let samples = match buffer.samples {
                Samples::U8(_) => "8-bit unsigned",
                Samples::I16(_) => "16-bit",
                Samples::I24(_) => "24-bit",
                Samples::I32(_) => "32-bit",
                Samples::F32(_) => "32-bit float",
                _ => "other",
            };
            let seconds = buffer.frames() as f64 / f64::from(buffer.sample_rate.max(1));
            lines.extend([
                format!("sample rate: {} Hz", buffer.sample_rate),
                format!("channels: {}", buffer.channels),
                format!("samples: {samples}"),
                format!("duration: {seconds:.3} s ({} frames)", buffer.frames()),
            ]);
        }
        Object::Font(font) => {
            let outlines = match &font.flavor {
                b"OTTO" => "CFF",
                _ => "TrueType",
            };
            let glyphs = font.table(b"maxp").and_then(|maxp| maxp.get(4..6));
            let tags = font.tables.iter().map(|(tag, _)| tag.escape_ascii());
            lines.extend([
                format!("outlines: {outlines}"),
                format!(
                    "glyphs: {}",
                    glyphs.map_or_else(none, |count| {
                        u16::from_be_bytes([count[0], count[1]]).to_string()
                    })
                ),
                format!(
                    "tables: {}",
                    tags.map(|tag| tag.to_string().trim_end().to_string())
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            ]);
        }
        _ => {}
    }
    lines.join("\n") + "\n"
}

/// The format the file extension names, if any.
fn extension_format(path: &Path) -> Option<FormatId> {
    path.extension()
        .and_then(OsStr::to_str)
        .and_then(FormatId::from_name)
}
