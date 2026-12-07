#![deny(unsafe_code)]

mod args;
mod commands;
mod registry;

use std::process::ExitCode;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match args::parse(&argv) {
        args::ParseOutcome::Help => {
            println!("{}", args::USAGE);
            ExitCode::SUCCESS
        }
        args::ParseOutcome::UsageError(message) => {
            eprintln!("error: {message}");
            eprintln!("{}", args::USAGE);
            ExitCode::from(2)
        }
        args::ParseOutcome::Run(command) => match commands::run(command, &registry::build()) {
            Ok(code) => ExitCode::from(code),
            Err(error) => {
                eprintln!("error: {error}");
                ExitCode::from(1)
            }
        },
    }
}
