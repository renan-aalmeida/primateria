//! Shared harness for `primateria-compare`: inputs, timing, peak memory and result rows.
//!
//! Not a Primateria crate: it needs `unsafe` for the counting allocator below.

pub mod reliability;
pub mod report;
pub mod speed;

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- allocator

/// Counts live heap bytes while `TRACK` is on; refuses past `CAP`.
pub struct Counting;

static TRACK: AtomicBool = AtomicBool::new(false);
static CURRENT: AtomicIsize = AtomicIsize::new(0);
static PEAK: AtomicIsize = AtomicIsize::new(0);
static CAP: AtomicIsize = AtomicIsize::new(isize::MAX);

#[global_allocator]
static ALLOC: Counting = Counting;

impl Counting {
    fn grow(size: usize) -> bool {
        if !TRACK.load(Relaxed) {
            return true;
        }
        let now = CURRENT.fetch_add(size as isize, Relaxed) + size as isize;
        if now > CAP.load(Relaxed) {
            CURRENT.fetch_sub(size as isize, Relaxed);
            return false;
        }
        PEAK.fetch_max(now, Relaxed);
        true
    }

    fn shrink(size: usize) {
        if TRACK.load(Relaxed) {
            CURRENT.fetch_sub(size as isize, Relaxed);
        }
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !Self::grow(layout.size()) {
            return std::ptr::null_mut();
        }
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if !Self::grow(layout.size()) {
            return std::ptr::null_mut();
        }
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        Self::shrink(layout.size());
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > layout.size() {
            if !Self::grow(new_size - layout.size()) {
                return std::ptr::null_mut();
            }
        } else {
            Self::shrink(layout.size() - new_size);
        }
        System.realloc(ptr, layout, new_size)
    }
}

/// Peak live heap bytes while `f` runs, its result still alive.
pub fn peak_bytes<R>(f: impl FnOnce() -> R) -> u64 {
    CURRENT.store(0, Relaxed);
    PEAK.store(0, Relaxed);
    TRACK.store(true, Relaxed);
    let result = f();
    let peak = PEAK.load(Relaxed).max(0) as u64;
    TRACK.store(false, Relaxed);
    drop(result);
    peak
}

/// From here on every allocation counts, and one that would take the live
/// total past `cap` bytes fails, which aborts the process with
/// "memory allocation of N bytes failed". For the `one` child process only.
pub fn cap_memory(cap: usize) {
    CAP.store(cap.min(isize::MAX as usize) as isize, Relaxed);
    CURRENT.store(0, Relaxed);
    TRACK.store(true, Relaxed);
}

// ---------------------------------------------------------------- timing

/// Above this per run, `measure` and the Python scripts settle for 1 timed run.
pub const SLOW: Duration = Duration::from_secs(1);

/// Median wall time of `f` over repeated runs, plus its peak heap bytes.
pub struct Measurement {
    pub median: Duration,
    pub runs: u32,
    pub peak_bytes: u64,
}

/// One peak-memory run, warmup, then timed runs until both the time budget
/// and the minimum run count are met. A case slower than `SLOW` per run gets
/// no warmup and 1 timed run. This is one pass: `run.sh` measures 5 passes
/// and `merge` keeps each cell's median across them. `quick` is for checking
/// that the code runs, never for numbers.
pub fn measure<R>(quick: bool, mut f: impl FnMut() -> R) -> Measurement {
    let (mut warmup, budget, mut min_runs) = if quick {
        (1, Duration::from_millis(200), 3)
    } else {
        (1, Duration::from_millis(600), 3)
    };
    let first = Instant::now();
    let peak = peak_bytes(&mut f);
    if first.elapsed() > SLOW {
        (warmup, min_runs) = (0, 1);
    }
    for _ in 0..warmup {
        black_box(f());
    }
    let mut times = Vec::new();
    let start = Instant::now();
    while times.len() < 500 && (times.len() < min_runs || start.elapsed() < budget) {
        let t = Instant::now();
        black_box(f());
        times.push(t.elapsed());
    }
    times.sort();
    Measurement {
        median: times[times.len() / 2],
        runs: times.len() as u32,
        peak_bytes: peak,
    }
}

// ---------------------------------------------------------------- rows

/// One measured (format, op, input, lib) cell. Written to and read from
/// `results/*.csv`; the Python scripts write the same columns.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// "image", "audio", "data" or "document".
    pub class: String,
    /// Primateria format name: "jpeg", "flac", "json"...
    pub format: String,
    /// "decode" or "encode".
    pub op: String,
    /// Input name, e.g. "kodim23" or "records-50k".
    pub input: String,
    /// Size of the encoded file: the input for decode, this lib's output for encode.
    pub file_bytes: u64,
    /// Units of work for throughput: pixels, samples (frames × channels) or bytes.
    pub work: u64,
    /// "px", "samples" or "B".
    pub work_unit: String,
    /// "primateria", "image", "symphonia", "pillow"...
    pub lib: String,
    pub median_ns: u64,
    pub runs: u32,
    /// 0 when unknown (the Python scripts).
    pub peak_bytes: u64,
    /// Free text without commas, e.g. "max pixel diff 1".
    pub note: String,
}

pub const CSV_HEADER: &str =
    "class,format,op,input,file_bytes,work,work_unit,lib,median_ns,runs,peak_bytes,note";

impl Row {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        class: &str,
        format: &str,
        op: &str,
        input: &str,
        file_bytes: usize,
        work: u64,
        work_unit: &str,
        lib: &str,
        m: &Measurement,
    ) -> Row {
        Row {
            class: class.into(),
            format: format.into(),
            op: op.into(),
            input: input.into(),
            file_bytes: file_bytes as u64,
            work,
            work_unit: work_unit.into(),
            lib: lib.into(),
            median_ns: m.median.as_nanos() as u64,
            runs: m.runs,
            peak_bytes: m.peak_bytes,
            note: String::new(),
        }
    }

    pub fn note(mut self, note: impl Into<String>) -> Row {
        self.note = note.into();
        self
    }

    pub fn to_csv(&self) -> String {
        format!(
            "{},{},{},{},{},{},{},{},{},{},{},{}",
            self.class,
            self.format,
            self.op,
            self.input,
            self.file_bytes,
            self.work,
            self.work_unit,
            self.lib,
            self.median_ns,
            self.runs,
            self.peak_bytes,
            self.note.replace(',', ";")
        )
    }

    pub fn from_csv(line: &str) -> Option<Row> {
        let f: Vec<&str> = line.trim_end().splitn(12, ',').collect();
        if f.len() != 12 {
            return None;
        }
        Some(Row {
            class: f[0].into(),
            format: f[1].into(),
            op: f[2].into(),
            input: f[3].into(),
            file_bytes: f[4].parse().ok()?,
            work: f[5].parse().ok()?,
            work_unit: f[6].into(),
            lib: f[7].into(),
            median_ns: f[8].parse().ok()?,
            runs: f[9].parse().ok()?,
            peak_bytes: f[10].parse().ok()?,
            note: f[11].into(),
        })
    }
}

// ---------------------------------------------------------------- paths

fn dir(env: &str, default: &str) -> PathBuf {
    std::env::var_os(env)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(default))
}

/// `$COMPARE_INPUTS`, else `compare/inputs` (made by `inputs.sh`).
pub fn inputs_dir() -> PathBuf {
    dir("COMPARE_INPUTS", "inputs")
}

/// `$COMPARE_SUITES`, else `compare/suites` (made by `fetch.sh`).
pub fn suites_dir() -> PathBuf {
    dir("COMPARE_SUITES", "suites")
}

/// `$COMPARE_RESULTS`, else `compare/results`.
pub fn results_dir() -> PathBuf {
    dir("COMPARE_RESULTS", "results")
}

/// Reads `inputs_dir()/rel`, or panics saying how to make it.
pub fn read_input(rel: &str) -> Vec<u8> {
    let path = inputs_dir().join(rel);
    std::fs::read(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}. Run compare/fetch.sh and compare/inputs.sh first.",
            path.display()
        )
    })
}

/// Writes rows to `results_dir()/name` with the header line.
pub fn write_csv(name: &str, rows: &[Row]) -> std::io::Result<PathBuf> {
    let dir = results_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    let mut text = String::from(CSV_HEADER);
    text.push('\n');
    for row in rows {
        text.push_str(&row.to_csv());
        text.push('\n');
    }
    std::fs::write(&path, text)?;
    Ok(path)
}

/// The rows of a results CSV, or `None` when the file is not one.
pub fn read_csv(path: &Path) -> Option<Vec<Row>> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    (lines.next().map(str::trim_end) == Some(CSV_HEADER))
        .then(|| lines.filter_map(Row::from_csv).collect())
}

/// One row per (class, format, op, input, lib) in first-seen order, from the
/// same CSV of several passes: the median of the passes' medians, their runs
/// summed and the largest peak. A burst of background load then moves one
/// pass, not the result.
pub fn merge(passes: &[Vec<Row>]) -> Vec<Row> {
    let same = |a: &Row, b: &Row| {
        (&a.class, &a.format, &a.op, &a.input, &a.lib)
            == (&b.class, &b.format, &b.op, &b.input, &b.lib)
    };
    let mut cells: Vec<(Row, Vec<u64>)> = Vec::new();
    for row in passes.iter().flatten() {
        match cells.iter_mut().find(|(r, _)| same(r, row)) {
            Some((r, times)) => {
                times.push(row.median_ns);
                r.runs += row.runs;
                r.peak_bytes = r.peak_bytes.max(row.peak_bytes);
            }
            None => cells.push((row.clone(), vec![row.median_ns])),
        }
    }
    cells
        .into_iter()
        .map(|(mut r, mut times)| {
            times.sort_unstable();
            r.median_ns = times[times.len() / 2];
            r
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_the_median_pass_of_each_cell() {
        let row = |lib: &str, ns: u64, peak: u64| {
            let m = Measurement {
                median: Duration::from_nanos(ns),
                runs: 3,
                peak_bytes: peak,
            };
            Row::new("image", "png", "decode", "k", 1, 1, "px", lib, &m)
        };
        let passes = vec![
            vec![row("primateria", 10, 5), row("image", 7, 1)],
            vec![row("primateria", 90, 6), row("image", 8, 1)],
            vec![row("primateria", 20, 4), row("image", 6, 1)],
        ];
        let merged = merge(&passes);
        let got: Vec<_> = merged
            .iter()
            .map(|r| (r.lib.as_str(), r.median_ns, r.runs, r.peak_bytes))
            .collect();
        assert_eq!(got, [("primateria", 20, 9, 6), ("image", 7, 9, 1)]);
    }

    #[test]
    fn row_round_trips_through_csv() {
        let m = Measurement {
            median: Duration::from_micros(1500),
            runs: 12,
            peak_bytes: 4096,
        };
        let row = Row::new(
            "image", "png", "decode", "kodim23", 600_000, 393_216, "px", "primateria", &m,
        )
        .note("max diff 0, exact");
        let back = Row::from_csv(&row.to_csv()).unwrap();
        assert_eq!(back.note, "max diff 0; exact");
        assert_eq!(back.median_ns, 1_500_000);
        assert_eq!(
            Row {
                note: row.note.replace(',', ";"),
                ..row
            },
            back
        );
    }

    #[test]
    fn peak_counts_a_live_allocation() {
        let peak = peak_bytes(|| vec![0u8; 1 << 20]);
        assert!(peak >= 1 << 20, "peak {peak}");
    }

    #[test]
    fn measure_runs_at_least_the_minimum() {
        let m = measure(true, || (0..1000u32).sum::<u32>());
        assert!(m.runs >= 3);
    }
}
