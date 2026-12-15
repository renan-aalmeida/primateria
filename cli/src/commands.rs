use std::ffi::OsStr;
use std::path::Path;

use midas::{Error, FormatId, Limits, Registry, Result};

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
        Command::Formats => {
            for format in registry.formats() {
                println!("{format}\t{}", format.class());
            }
            Ok(0)
        }
    }
}

/// The format the file extension names, if any.
fn extension_format(path: &Path) -> Option<FormatId> {
    path.extension()
        .and_then(OsStr::to_str)
        .and_then(FormatId::from_name)
}
