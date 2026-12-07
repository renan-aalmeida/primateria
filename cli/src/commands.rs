use std::ffi::OsStr;

use midas_core::{Error, FormatId, Registry, Result};

use crate::args::Command;

/// Returns the process exit code for success paths (0), or the error to report (exit 1).
pub(crate) fn run(command: Command, registry: &Registry) -> Result<u8> {
    match command {
        Command::Convert { input, output, to } => {
            let target = match to {
                Some(format) => format,
                None => output
                    .extension()
                    .and_then(OsStr::to_str)
                    .and_then(FormatId::from_name)
                    .ok_or(Error::UnsupportedFormat)?,
            };
            let bytes = std::fs::read(&input)?;
            let converted = registry.convert(&bytes, target)?;
            std::fs::write(&output, &converted)?;
            Ok(0)
        }
        Command::Probe { input } => {
            let bytes = std::fs::read(&input)?;
            match registry.probe(&bytes) {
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
                println!("{format}");
            }
            Ok(0)
        }
    }
}
