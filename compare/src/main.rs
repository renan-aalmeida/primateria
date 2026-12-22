use std::path::PathBuf;

use primateria_compare::{merge, read_csv, reliability, report, speed, write_csv};

type Run = fn(bool) -> Vec<primateria_compare::Row>;

const USAGE: &str = "\
usage:
  primateria-compare speed <images|audio|data|documents|all> [--quick]
  primateria-compare reliability <suites|hostile|all> [--quick]
  primateria-compare merge <pass-dir>...          (each cell's median across passes, into results/)
  primateria-compare report
  primateria-compare one <lib> <format> <file>   (child process for `reliability hostile`)

--quick only checks that the code runs: never publish its numbers.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quick = args.iter().any(|a| a == "--quick");
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|a| *a != "--quick")
        .collect();
    match words.as_slice() {
        ["speed", which] => {
            let classes: &[(&str, Run)] = &[
                ("images", speed::images::run),
                ("audio", speed::audio::run),
                ("data", speed::data::run),
                ("documents", speed::documents::run),
            ];
            let mut matched = false;
            for (name, run) in classes {
                if *which == "all" || which == name {
                    matched = true;
                    let rows = run(quick);
                    let path = write_csv(&format!("speed-{name}.csv"), &rows).expect("write csv");
                    eprintln!("{name}: {} rows → {}", rows.len(), path.display());
                }
            }
            if !matched {
                exit_usage();
            }
        }
        ["reliability", which] => match *which {
            "suites" => reliability::suites(quick),
            "hostile" => reliability::hostile(quick),
            "all" => {
                reliability::suites(quick);
                reliability::hostile(quick);
            }
            _ => exit_usage(),
        },
        ["merge", dirs @ ..] if !dirs.is_empty() => {
            let dirs: Vec<PathBuf> = dirs.iter().map(PathBuf::from).collect();
            let mut names: Vec<String> = std::fs::read_dir(&dirs[0])
                .expect("read the first pass folder")
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".csv"))
                .collect();
            names.sort();
            for name in names {
                let passes: Vec<_> = dirs
                    .iter()
                    .filter_map(|d| read_csv(&d.join(&name)))
                    .collect();
                if passes.is_empty() {
                    continue;
                }
                let rows = merge(&passes);
                let path = write_csv(&name, &rows).expect("write csv");
                eprintln!(
                    "{name}: {} passes, {} rows → {}",
                    passes.len(),
                    rows.len(),
                    path.display()
                );
            }
        }
        ["report"] => print!("{}", report::markdown()),
        ["one", lib, format, file] => {
            if let Err(e) = reliability::one(lib, format, file) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        _ => exit_usage(),
    }
}

fn exit_usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}
