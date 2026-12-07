use std::path::PathBuf;

use midas_core::FormatId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Convert {
        input: PathBuf,
        output: PathBuf,
        to: Option<FormatId>,
    },
    Probe {
        input: PathBuf,
    },
    Formats,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ParseOutcome {
    Run(Command),
    Help,
    UsageError(String),
}

pub(crate) const USAGE: &str = "\
usage:
  midas convert <input> <output> [--to <format>]
  midas probe <input>
  midas formats
  midas help

run 'midas formats' to list the formats compiled into this build
exit codes: 0 ok, 1 conversion error, 2 usage";

/// `argv` excludes the program name.
pub(crate) fn parse(argv: &[String]) -> ParseOutcome {
    let Some(command) = argv.first() else {
        return ParseOutcome::Help;
    };
    match command.as_str() {
        "help" | "--help" | "-h" => ParseOutcome::Help,
        "convert" => parse_convert(&argv[1..]),
        "probe" => parse_probe(&argv[1..]),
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
    let mut to: Option<FormatId> = None;
    let mut index = 0;

    while index < args.len() {
        let arg = &args[index];
        if arg == "--to" {
            let Some(name) = args.get(index + 1) else {
                return ParseOutcome::UsageError("missing value for --to".to_string());
            };
            let Some(format) = FormatId::from_name(name) else {
                return ParseOutcome::UsageError(format!("unknown target format: {name}"));
            };
            if to.is_some() {
                return ParseOutcome::UsageError("duplicate --to".to_string());
            }
            to = Some(format);
            index += 2;
            continue;
        }
        operands.push(PathBuf::from(arg));
        index += 1;
    }

    match operands.len() {
        0 => ParseOutcome::UsageError("missing input and output paths".to_string()),
        1 => ParseOutcome::UsageError("missing output path".to_string()),
        2 => {
            let output = operands.pop().unwrap_or_default();
            let input = operands.pop().unwrap_or_default();
            ParseOutcome::Run(Command::Convert { input, output, to })
        }
        _ => ParseOutcome::UsageError(format!("unexpected argument: {}", operands[2].display())),
    }
}

fn parse_probe(args: &[String]) -> ParseOutcome {
    match args {
        [] => ParseOutcome::UsageError("missing input path".to_string()),
        [input] => ParseOutcome::Run(Command::Probe {
            input: PathBuf::from(input),
        }),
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
                to: None,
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
                to: Some(FormatId::Png),
            })
        );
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
