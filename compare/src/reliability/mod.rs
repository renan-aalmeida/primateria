//! Reliability: conformance suites and hostile inputs, Midas against the popular crate.

/// Runs every conformance suite, writes `results/suites.csv`, prints a summary.
pub fn suites(quick: bool) {
    let _ = quick;
    eprintln!("reliability suites: not implemented yet");
}

/// Mutates inputs, decodes each in a `one` child process, writes `results/hostile.csv`.
pub fn hostile(quick: bool) {
    let _ = quick;
    eprintln!("reliability hostile: not implemented yet");
}

/// Child process body: decode `path` as `format` with `lib`.
/// `Ok` → exit 0, `Err` → exit 1; a panic exits 101 and an allocation past
/// the cap aborts.
pub fn one(lib: &str, format: &str, path: &str) -> Result<(), String> {
    Err(format!("one {lib} {format} {path}: not implemented yet"))
}

/// Markdown for `report`: the suite and hostile-input tables from
/// `results/suites.csv` and `results/hostile.csv`, or "" if absent.
pub fn markdown() -> String {
    String::new()
}
