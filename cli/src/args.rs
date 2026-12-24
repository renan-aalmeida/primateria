use std::path::PathBuf;

use primateria::{EncodeOptions, FormatId, Subsampling};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Convert {
        input: PathBuf,
        output: PathBuf,
        from: Option<FormatId>,
        to: Option<FormatId>,
        options: EncodeOptions,
        /// The workbook sheet to convert, by name or number from 1.
        sheet: Option<String>,
    },
    Probe {
        input: PathBuf,
    },
    Info {
        input: PathBuf,
    },
    Formats,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParseOutcome {
    Run(Command),
    Help,
    Version,
    UsageError(String),
}

pub(crate) const USAGE: &str = "\
usage:
  prima convert <input> <output> [--from <format>] [--to <format>] [--quality <1-100>]
                [--subsampling <444|422|420>] [--background <RRGGBB>] [--bitrate <kbps>]
                [--sheet <name|number>] [--tables]
  prima probe <input>
  prima info <input>
  prima formats
  prima help
  prima --version

convert, probe and info detect the source format from the content; when that
is ambiguous, the input file's extension decides. info decodes the file and
prints its size, pixel format, orientation, DPI, ICC and EXIF (images),
sample rate, channels and duration (audio) or outlines, glyphs and tables
(fonts)

convert options:
  --from <format>        source format; skips detection
  --to <format>          target format; default: the output file's extension
  --quality <1-100>      JPEG quality, default 90; for WebP, writes a lossy file:
                         default 80 from a JPEG, else lossless
  --subsampling <444|422|420>
                         JPEG chroma subsampling; 420 makes the smallest files;
                         default 444
  --background <RRGGBB>  hex colour behind transparent pixels in formats
                         without alpha (JPEG); default ffffff
  --bitrate <kbps>       MP3 bitrate: 32, 40, 48, 56, 64, 80, 96, 112, 128, 160,
                         192, 224, 256 or 320; default 192. For sound under
                         32 kHz: 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112,
                         128, 144 or 160; default 32 to 96, by the sample rate
  --sheet <name|number>  the XLSX or ODS sheet to convert, or the table of a
                         document, by name or by number from 1; needed for
                         targets that hold one table (CSV, TSV) when there are
                         several
  --tables               when a document becomes a spreadsheet or other data,
                         leave out what is not in its tables

run 'prima formats' to list the formats compiled into this build, with their class
(a file converts to formats of its own class; an image also to PDF, data also to
documents, and the tables of a document also to data)
exit codes: 0 ok, 1 conversion error, 2 usage";

/// `argv` excludes the program name.
pub(crate) fn parse(argv: &[String]) -> ParseOutcome {
    let Some(command) = argv.first() else {
        return ParseOutcome::Help;
    };
    match command.as_str() {
        "help" | "--help" | "-h" => ParseOutcome::Help,
        "version" | "--version" | "-V" => ParseOutcome::Version,
        "convert" => parse_convert(&argv[1..]),
        "probe" => parse_input(&argv[1..], |input| Command::Probe { input }),
        "info" => parse_input(&argv[1..], |input| Command::Info { input }),
        "formats" => {
            if argv.len() > 1 {
                ParseOutcome::UsageError(format!("unexpected argument: {}", argv[1]))
            } else {
                ParseOutcome::Run(Command::Formats)
            }
        }
        other => ParseOutcome::UsageError(format!("unknown command: {other}")),
    }
}

fn parse_convert(args: &[String]) -> ParseOutcome {
    let mut operands: Vec<PathBuf> = Vec::new();
    let mut from: Option<FormatId> = None;
    let mut to: Option<FormatId> = None;
    let mut options = EncodeOptions::default();
    let mut sheet: Option<String> = None;
    let mut seen: Vec<&str> = Vec::new();
    let mut index = 0;

    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--tables" {
            options = options.with_tables_only(true);
            index += 1;
            continue;
        }
        if !matches!(
            arg,
            "--from"
                | "--to"
                | "--quality"
                | "--subsampling"
                | "--background"
                | "--bitrate"
                | "--sheet"
        ) {
            operands.push(PathBuf::from(arg));
            index += 1;
            continue;
        }
        let Some(value) = args.get(index + 1) else {
            return ParseOutcome::UsageError(format!("missing value for {arg}"));
        };
        if seen.contains(&arg) {
            return ParseOutcome::UsageError(format!("duplicate {arg}"));
        }
        seen.push(arg);
        match arg {
            "--from" => match FormatId::from_name(value) {
                Some(format) => from = Some(format),
                None => return ParseOutcome::UsageError(format!("unknown source format: {value}")),
            },
            "--to" => match FormatId::from_name(value) {
                Some(format) => to = Some(format),
                None => return ParseOutcome::UsageError(format!("unknown target format: {value}")),
            },
            "--quality" => match value.parse::<u8>() {
                Ok(quality @ 1..=100) => options = options.with_quality(quality),
                _ => {
                    return ParseOutcome::UsageError(format!(
                        "invalid --quality {value:?}: expected a whole number from 1 to 100"
                    ))
                }
            },
            "--subsampling" => match value.as_str() {
                "444" => options = options.with_subsampling(Subsampling::Y444),
                "422" => options = options.with_subsampling(Subsampling::Y422),
                "420" => options = options.with_subsampling(Subsampling::Y420),
                _ => {
                    return ParseOutcome::UsageError(format!(
                        "invalid --subsampling {value:?}: expected 444, 422 or 420"
                    ))
                }
            },
            "--sheet" => sheet = Some(value.clone()),
            "--bitrate" => match value.parse::<u16>() {
                // The encoder checks the value against its own list.
                Ok(kbps) => options = options.with_bitrate(kbps),
                Err(_) => {
                    return ParseOutcome::UsageError(format!(
                        "invalid --bitrate {value:?}: expected a whole number of kbit/s"
                    ))
                }
            },
            _ => match parse_hex_rgb(value) {
                Some(rgb) => options = options.with_background(rgb),
                None => {
                    return ParseOutcome::UsageError(format!(
                    "invalid --background {value:?}: expected six hex digits RRGGBB, e.g. ffffff"
                ))
                }
            },
        }
        index += 2;
    }

    match operands.len() {
        0 => ParseOutcome::UsageError("missing input and output paths".to_string()),
        1 => ParseOutcome::UsageError("missing output path".to_string()),
        2 => {
            let output = operands.pop().unwrap_or_default();
            let input = operands.pop().unwrap_or_default();
            ParseOutcome::Run(Command::Convert {
                input,
                output,
                from,
                to,
                options,
                sheet,
            })
        }
        _ => ParseOutcome::UsageError(format!("unexpected argument: {}", operands[2].display())),
    }
}

/// `RRGGBB`, exactly six ASCII hex digits, either case.
fn parse_hex_rgb(hex: &str) -> Option<[u8; 3]> {
    // from_str_radix alone would accept a sign, as in "+f+f+f".
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// A command that takes exactly one input path.
fn parse_input(args: &[String], command: fn(PathBuf) -> Command) -> ParseOutcome {
    match args {
        [] => ParseOutcome::UsageError("missing input path".to_string()),
        [input] => ParseOutcome::Run(command(PathBuf::from(input))),
        [_, extra, ..] => ParseOutcome::UsageError(format!("unexpected argument: {extra}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_convert_with_extension_target() {
        let outcome = parse(&argv(&["convert", "a.webp", "b.png"]));
        assert_eq!(
            outcome,
            ParseOutcome::Run(Command::Convert {
                input: PathBuf::from("a.webp"),
                output: PathBuf::from("b.png"),
                from: None,
                to: None,
                options: EncodeOptions::default(),
                sheet: None,
            })
        );
    }

    #[test]
    fn parses_convert_with_to_flag() {
        let outcome = parse(&argv(&["convert", "a.webp", "b.bin", "--to", "png"]));
        assert_eq!(
            outcome,
            ParseOutcome::Run(Command::Convert {
                input: PathBuf::from("a.webp"),
                output: PathBuf::from("b.bin"),
                from: None,
                to: Some(FormatId::Png),
                options: EncodeOptions::default(),
                sheet: None,
            })
        );
    }

    #[test]
    fn parses_quality_and_background() {
        let outcome = parse(&argv(&[
            "convert",
            "a.png",
            "b.jpg",
            "--quality",
            "75",
            "--background",
            "00fF80",
        ]));
        assert_eq!(
            outcome,
            ParseOutcome::Run(Command::Convert {
                input: PathBuf::from("a.png"),
                output: PathBuf::from("b.jpg"),
                from: None,
                to: None,
                options: EncodeOptions::default()
                    .with_quality(75)
                    .with_background([0x00, 0xFF, 0x80]),
                sheet: None,
            })
        );
    }

    #[test]
    fn parses_sheet() {
        let outcome = parse(&argv(&[
            "convert", "a.xlsx", "b.csv", "--sheet", "Vendas 2",
        ]));
        assert!(matches!(
            outcome,
            ParseOutcome::Run(Command::Convert { sheet: Some(sheet), .. }) if sheet == "Vendas 2"
        ));
        assert_eq!(
            usage_error(&["convert", "a", "b", "--sheet"]),
            "missing value for --sheet"
        );
    }

    #[test]
    fn parses_bitrate_and_rejects_non_numbers() {
        let outcome = parse(&argv(&["convert", "a.wav", "b.mp3", "--bitrate", "128"]));
        assert!(matches!(
            outcome,
            ParseOutcome::Run(Command::Convert { options, .. }) if options.bitrate() == Some(128)
        ));
        let message = usage_error(&["convert", "a.wav", "b.mp3", "--bitrate", "fast"]);
        assert!(message.contains("invalid --bitrate"), "{message}");
    }

    #[test]
    fn parses_subsampling_and_rejects_other_values() {
        for (value, subsampling) in [
            ("444", Subsampling::Y444),
            ("422", Subsampling::Y422),
            ("420", Subsampling::Y420),
        ] {
            let outcome = parse(&argv(&["convert", "a", "b.jpg", "--subsampling", value]));
            assert!(matches!(
                outcome,
                ParseOutcome::Run(Command::Convert { options, .. })
                    if options.subsampling() == Some(subsampling)
            ));
        }
        for value in ["411", "4:2:0", "yuv420", ""] {
            let message = usage_error(&["convert", "a", "b.jpg", "--subsampling", value]);
            assert!(message.contains("invalid --subsampling"), "{message}");
        }
    }

    #[test]
    fn quality_bounds_are_accepted() {
        for quality in ["1", "100"] {
            let outcome = parse(&argv(&["convert", "a", "b.jpg", "--quality", quality]));
            assert!(matches!(outcome, ParseOutcome::Run(_)), "{quality}");
        }
    }

    fn usage_error(items: &[&str]) -> String {
        match parse(&argv(items)) {
            ParseOutcome::UsageError(message) => message,
            other => panic!("expected a usage error for {items:?}, got {other:?}"),
        }
    }

    #[test]
    fn rejects_invalid_quality() {
        for quality in ["0", "101", "256", "-1", "abc", "7.5", ""] {
            let message = usage_error(&["convert", "a", "b.jpg", "--quality", quality]);
            assert!(message.contains("invalid --quality"), "{message}");
            assert!(message.contains("1 to 100"), "{message}");
        }
    }

    #[test]
    fn rejects_invalid_background() {
        for background in [
            "fff", "fffffff", "gggggg", "+f+f+f", "#ffffff", "ff ff ff", "",
        ] {
            let message = usage_error(&["convert", "a", "b.jpg", "--background", background]);
            assert!(message.contains("invalid --background"), "{message}");
            assert!(message.contains("RRGGBB"), "{message}");
        }
    }

    #[test]
    fn rejects_missing_and_duplicate_option_values() {
        assert_eq!(
            usage_error(&["convert", "a", "b", "--quality"]),
            "missing value for --quality"
        );
        assert_eq!(
            usage_error(&["convert", "a", "b", "--background"]),
            "missing value for --background"
        );
        assert_eq!(
            usage_error(&["convert", "a", "b", "--quality", "5", "--quality", "6"]),
            "duplicate --quality"
        );
        assert_eq!(
            usage_error(&["convert", "a", "b", "--to", "png", "--to", "png"]),
            "duplicate --to"
        );
    }

    #[test]
    fn parses_info() {
        assert_eq!(
            parse(&argv(&["info", "a.jpg"])),
            ParseOutcome::Run(Command::Info {
                input: PathBuf::from("a.jpg"),
            })
        );
        assert!(matches!(
            parse(&argv(&["info"])),
            ParseOutcome::UsageError(_)
        ));
        assert!(matches!(
            parse(&argv(&["info", "a", "b"])),
            ParseOutcome::UsageError(_)
        ));
    }

    #[test]
    fn parses_probe() {
        let outcome = parse(&argv(&["probe", "a.webp"]));
        assert_eq!(
            outcome,
            ParseOutcome::Run(Command::Probe {
                input: PathBuf::from("a.webp"),
            })
        );
    }

    #[test]
    fn parses_formats() {
        assert_eq!(
            parse(&argv(&["formats"])),
            ParseOutcome::Run(Command::Formats)
        );
    }

    #[test]
    fn rejects_unknown_target_format() {
        let outcome = parse(&argv(&["convert", "a", "b", "--to", "xyz"]));
        match outcome {
            ParseOutcome::UsageError(message) => {
                assert!(message.contains("unknown target format"), "{message}");
            }
            other => panic!("expected a usage error, got {other:?}"),
        }
    }

    #[test]
    fn rejects_missing_arguments() {
        assert!(matches!(
            parse(&argv(&["convert", "a"])),
            ParseOutcome::UsageError(_)
        ));
        assert!(matches!(
            parse(&argv(&["probe"])),
            ParseOutcome::UsageError(_)
        ));
        assert!(matches!(
            parse(&argv(&["convert"])),
            ParseOutcome::UsageError(_)
        ));
    }

    #[test]
    fn help_is_not_an_error() {
        assert_eq!(parse(&argv(&["help"])), ParseOutcome::Help);
        assert_eq!(parse(&argv(&["--help"])), ParseOutcome::Help);
        assert_eq!(parse(&[]), ParseOutcome::Help);
    }
}
