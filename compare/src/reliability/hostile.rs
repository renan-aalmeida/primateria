//! Hostile inputs: truncated, byte-flipped and size-field-bombed copies of
//! `tests/corpus/ok`, plus one deep-nesting file per data format, each decoded
//! by `primateria-compare one <lib> <format> <file>` in a child process.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use super::competitor;

pub const HEADER: &str = "format,lib,cases,ok,error,panic,timeout,over_memory,crash,max_ms";

const FORMATS: [&str; 20] = [
    "png", "jpeg", "webp", "bmp", "gif", "tiff", "ico", "pnm", "qoi", "tga", "wav", "aiff", "flac",
    "mp3", "vorbis", "json", "yaml", "toml", "csv", "xml",
];
const TIMEOUT: Duration = Duration::from_secs(5);
const DEPTH: usize = 100_000;

/// xorshift64: deterministic, no `rand` crate.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// FNV-1a, to seed each corpus file's generator from its name.
fn fnv(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Truncations, single-byte flips and size-field bombs per corpus file.
fn counts(quick: bool) -> (usize, usize, usize) {
    if quick {
        (4, 16, 8)
    } else {
        (16, 64, 32)
    }
}

/// Named mutants of `seed`: `truncs` evenly spaced truncations, `flips`
/// random bytes XORed with a random non-zero value, and `bombs` random 4-byte
/// windows in the first 256 bytes set to 0xFFFFFFFF or 0x7FFFFFFF (either
/// byte order).
fn mutants(
    seed: &[u8],
    key: u64,
    (truncs, flips, bombs): (usize, usize, usize),
) -> Vec<(String, Vec<u8>)> {
    let mut rng = Rng(key.max(1)); // xorshift never leaves 0
    let mut out = Vec::new();
    for i in 0..truncs {
        let len = seed.len() * i / truncs;
        out.push((format!("trunc{len}"), seed[..len].to_vec()));
    }
    for i in 0..flips {
        let mut m = seed.to_vec();
        if !m.is_empty() {
            let at = rng.below(m.len());
            m[at] ^= 1 + rng.below(255) as u8;
        }
        out.push((format!("flip{i}"), m));
    }
    let window = seed.len().min(256);
    for i in 0..bombs {
        let mut m = seed.to_vec();
        if window >= 4 {
            let at = rng.below(window - 3);
            let v: u32 = if rng.next() & 1 == 0 {
                0xFFFF_FFFF
            } else {
                0x7FFF_FFFF
            };
            let bytes = if rng.next() & 1 == 0 {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            };
            m[at..at + 4].copy_from_slice(&bytes);
        }
        out.push((format!("bomb{i}"), m));
    }
    out
}

/// `DEPTH` nested arrays (elements for XML), closed again.
fn deep(format: &str) -> Option<Vec<u8>> {
    let (prefix, open, close) = match format {
        "json" | "yaml" => ("", "[", "]"),
        "toml" => ("a = ", "[", "]"),
        "xml" => ("", "<a>", "</a>"),
        _ => return None,
    };
    Some(format!("{prefix}{}{}\n", open.repeat(DEPTH), close.repeat(DEPTH)).into_bytes())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Ok,
    Error,
    Panic,
    Timeout,
    OverMemory,
    Crash,
}

/// How a `one` child ended. `code` is `None` when it was killed or died by a signal.
fn classify(code: Option<i32>, timed_out: bool, stderr: &str) -> Outcome {
    if timed_out {
        Outcome::Timeout
    } else if stderr.contains("memory allocation of") {
        Outcome::OverMemory
    } else {
        match code {
            Some(0) => Outcome::Ok,
            Some(1) => Outcome::Error,
            Some(101) => Outcome::Panic,
            _ if stderr.contains("panicked") => Outcome::Panic,
            _ => Outcome::Crash,
        }
    }
}

/// Runs `exe one lib format file`, killed after `TIMEOUT`: outcome, wall ms, stderr.
fn run_child(exe: &Path, lib: &str, format: &str, file: &Path) -> (Outcome, u64, String) {
    let start = Instant::now();
    let mut child = Command::new(exe)
        .args(["one", lib, format])
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn primateria-compare one");
    let mut pipe = child.stderr.take().expect("stderr pipe");
    // Read on a thread so a chatty child can't block on a full pipe.
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait for child") {
            break Some(status);
        }
        if start.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    let ms = start.elapsed().as_millis() as u64;
    let stderr = reader.join().unwrap_or_default();
    (
        classify(status.and_then(|s| s.code()), status.is_none(), &stderr),
        ms,
        stderr,
    )
}

/// Writes every case to `results/hostile-cases/<format>/`: (format, path).
fn write_cases(quick: bool) -> Vec<(&'static str, PathBuf)> {
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/corpus/ok");
    let out = crate::results_dir().join("hostile-cases");
    let _ = std::fs::remove_dir_all(&out);
    let mut seeds: Vec<PathBuf> = std::fs::read_dir(&corpus)
        .unwrap_or_else(|e| panic!("{}: {e}", corpus.display()))
        .flatten()
        .map(|e| e.path())
        .collect();
    seeds.sort();
    let mut cases = Vec::new();
    let mut write = |format: &'static str, name: String, bytes: &[u8]| {
        let dir = out.join(format);
        std::fs::create_dir_all(&dir).expect("create hostile-cases dir");
        let path = dir.join(name);
        std::fs::write(&path, bytes).expect("write hostile case");
        cases.push((format, path));
    };
    for seed in seeds {
        let name = seed.file_name().unwrap().to_string_lossy().into_owned();
        let Some(format) = FORMATS
            .into_iter()
            .find(|f| name.starts_with(&format!("{f}-")))
        else {
            continue;
        };
        let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, "bin"));
        let bytes = std::fs::read(&seed).expect("read corpus file");
        for (tag, m) in mutants(&bytes, fnv(&name), counts(quick)) {
            write(format, format!("{stem}-{tag}.{ext}"), &m);
        }
    }
    for format in FORMATS {
        if let Some(bytes) = deep(format) {
            write(format, format!("deep.{format}"), &bytes);
        }
    }
    cases
}

#[derive(Default)]
struct Tally {
    cases: u32,
    counts: [u32; 6],
    max_ms: u64,
}

/// Mutates inputs, decodes each in a `one` child process, writes
/// `results/hostile.csv` and `results/hostile-failures.txt`, prints a summary.
pub fn hostile(quick: bool) {
    let exe = std::env::current_exe().expect("current exe");
    let cases = write_cases(quick);
    let jobs: Vec<(usize, &str)> = cases
        .iter()
        .enumerate()
        .flat_map(|(i, (format, _))| [(i, "primateria"), (i, competitor(format).unwrap())])
        .collect();
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get());
    eprintln!(
        "hostile: {} cases, {} runs on {workers} workers",
        cases.len(),
        jobs.len()
    );
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let mut done: Vec<(usize, Outcome, u64, String)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let j = next.fetch_add(1, Relaxed);
                        let Some(&(case, lib)) = jobs.get(j) else {
                            break;
                        };
                        let (format, path) = &cases[case];
                        let (outcome, ms, stderr) = run_child(&exe, lib, format, path);
                        mine.push((j, outcome, ms, stderr));
                        if j % 1000 == 999 {
                            eprintln!(
                                "  {} of {} runs, {:.0} s",
                                j + 1,
                                jobs.len(),
                                start.elapsed().as_secs_f64()
                            );
                        }
                    }
                    mine
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("worker"))
            .collect()
    });
    done.sort_by_key(|d| d.0);
    // On a busy machine a child can stall past the timeout: a timeout counts
    // only if a second run, alone, times out too.
    for d in done.iter_mut().filter(|d| d.1 == Outcome::Timeout) {
        let (case, lib) = jobs[d.0];
        let (format, path) = &cases[case];
        let (outcome, ms, stderr) = run_child(&exe, lib, format, path);
        eprintln!(
            "  timeout rerun {lib} {}: {outcome:?} in {ms} ms",
            path.display()
        );
        (d.1, d.2, d.3) = (outcome, ms, stderr);
    }

    let mut tallies: Vec<((&str, &str), Tally)> = FORMATS
        .iter()
        .flat_map(|f| [(*f, "primateria"), (*f, competitor(f).unwrap())])
        .map(|key| (key, Tally::default()))
        .collect();
    let mut failures = String::new();
    for (j, outcome, ms, stderr) in done {
        let (case, lib) = jobs[j];
        let (format, path) = &cases[case];
        let t = &mut tallies
            .iter_mut()
            .find(|(k, _)| *k == (*format, lib))
            .unwrap()
            .1;
        t.cases += 1;
        t.counts[outcome as usize] += 1;
        t.max_ms = t.max_ms.max(ms);
        if !matches!(outcome, Outcome::Ok | Outcome::Error) {
            let first = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
            failures.push_str(&format!(
                "{outcome:?} {lib} {format} {} {ms}ms: {first}\n",
                path.display()
            ));
        }
    }

    let mut csv = format!("{HEADER}\n");
    eprintln!("format  lib         cases    ok error panic timeout over_mem crash max_ms");
    for ((format, lib), t) in tallies.iter().filter(|(_, t)| t.cases > 0) {
        let [ok, error, panic, timeout, over, crash] = t.counts;
        csv.push_str(&format!(
            "{format},{lib},{},{ok},{error},{panic},{timeout},{over},{crash},{}\n",
            t.cases, t.max_ms
        ));
        eprintln!(
            "{format:<7} {lib:<11} {:>5} {ok:>5} {error:>5} {panic:>5} {timeout:>7} {over:>8} {crash:>5} {:>6}",
            t.cases, t.max_ms
        );
    }
    let out = crate::results_dir();
    std::fs::write(out.join("hostile.csv"), csv).expect("write hostile.csv");
    std::fs::write(out.join("hostile-failures.txt"), &failures)
        .expect("write hostile-failures.txt");
    eprint!("{failures}");
    eprintln!(
        "→ {} in {:.0} s",
        out.join("hostile.csv").display(),
        start.elapsed().as_secs_f64()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutants_are_deterministic_and_counted() {
        let seed = vec![0u8; 1000];
        let a = mutants(&seed, 42, counts(false));
        assert_eq!(a.len(), 16 + 64 + 32);
        assert_eq!(a, mutants(&seed, 42, counts(false)));
        assert_ne!(a, mutants(&seed, 43, counts(false)));
        assert_eq!(mutants(&seed, 42, counts(true)).len(), 4 + 16 + 8);

        let truncs: Vec<usize> = a[..16].iter().map(|(_, m)| m.len()).collect();
        assert_eq!(truncs, (0..16).map(|i| 1000 * i / 16).collect::<Vec<_>>());
        for (_, m) in &a[16..80] {
            assert_eq!(m.len(), 1000);
            assert_eq!(m.iter().zip(&seed).filter(|(x, y)| x != y).count(), 1);
        }
        for (_, m) in &a[80..] {
            let at = m.iter().zip(&seed).position(|(x, y)| x != y).unwrap();
            assert!(at + 4 <= 256, "window at {at}");
            let word = u32::from_le_bytes(m[at..at + 4].try_into().unwrap());
            assert!(
                [0xFFFF_FFFF, 0x7FFF_FFFF, 0xFFFF_FF7F].contains(&word),
                "{word:x}"
            );
        }
    }

    #[test]
    fn tiny_seeds_do_not_panic() {
        assert_eq!(mutants(&[], 1, counts(false)).len(), 112);
        assert_eq!(mutants(&[7, 8], 1, counts(true)).len(), 28);
    }

    #[test]
    fn deep_nesting_is_balanced() {
        let json = deep("json").unwrap();
        assert_eq!(json.len(), 2 * DEPTH + 1);
        assert!(deep("toml").unwrap().starts_with(b"a = [[["));
        assert!(deep("csv").is_none());
    }

    #[test]
    fn exit_statuses_classify() {
        use Outcome::*;
        assert_eq!(classify(Some(0), false, ""), Ok);
        assert_eq!(classify(Some(1), false, "corrupt data: x"), Error);
        assert_eq!(
            classify(Some(101), false, "thread 'main' panicked at src/x.rs"),
            Panic
        );
        assert_eq!(
            classify(
                Some(-1073740791),
                false,
                "thread 'main' panicked at x\nabort"
            ),
            Panic
        );
        assert_eq!(classify(None, true, ""), Timeout);
        assert_eq!(
            classify(
                Some(-1073740791),
                false,
                "memory allocation of 8 bytes failed"
            ),
            OverMemory
        );
        assert_eq!(
            classify(Some(134), false, "memory allocation of 8 bytes failed"),
            OverMemory
        );
        assert_eq!(
            classify(
                Some(-1073741571),
                false,
                "thread 'main' has overflowed its stack"
            ),
            Crash
        );
        assert_eq!(classify(None, false, ""), Crash);
    }
}
