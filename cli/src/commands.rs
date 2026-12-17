use std::ffi::OsStr;
use std::path::Path;

use primateria::{Error, FormatId, Limits, Object, Registry, Result, Samples};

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
        } => {
            let target = to
                .or_else(|| extension_format(&output))
                .ok_or(Error::UnsupportedFormat)?;
            let bytes = std::fs::read(&input)?;
            let source = from
                .or_else(|| registry.detect(&bytes, extension_format(&input)))
                .ok_or(Error::UnsupportedFormat)?;
            let converted =
                registry.convert_from(&bytes, source, target, &Limits::default(), &options)?;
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
            let Some(format) = registry.detect(&bytes, extension_format(&input)) else {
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
