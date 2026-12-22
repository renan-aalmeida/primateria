//! Conformance suites: PngSuite, JSONTestSuite, toml-test (TOML 1.0 list) and
//! yaml-test-suite, each run in-process against Primateria and the popular crate.

use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use primateria::{Error, FormatId, Limits, Object, PixelFormat, Registry, Value};
use serde_json::Value as Json;

pub const HEADER: &str =
    "suite,lib,cases,correct,wrong_accept,wrong_reject,unsupported,panics,note";

#[derive(Clone, Copy)]
enum Want {
    Accept,
    Reject,
    /// JSONTestSuite `i_`: either answer is correct.
    Either,
}

/// What a library did with one case. `Accept(None)`: no expected value to check.
enum Got {
    Accept(Option<bool>),
    Reject(String),
    Unsupported(String),
    Panic,
}

/// One (suite, lib) row of `suites.csv`, plus the cases it got wrong.
#[derive(Default)]
struct Tally {
    suite: &'static str,
    lib: &'static str,
    cases: u32,
    correct: u32,
    wrong_accept: u32,
    wrong_reject: u32,
    unsupported: u32,
    panics: u32,
    wrong_value: u32,
    /// Count per `UnsupportedFeature` message.
    unsupported_why: BTreeMap<String, u32>,
    note: String,
    failures: Vec<String>,
}

impl Tally {
    fn new(suite: &'static str, lib: &'static str) -> Tally {
        Tally {
            suite,
            lib,
            ..Tally::default()
        }
    }

    fn add(&mut self, path: &Path, want: Want, got: Got) {
        self.cases += 1;
        let failure = match (want, got) {
            (_, Got::Panic) => {
                self.panics += 1;
                "panic".to_string()
            }
            (Want::Accept, Got::Accept(Some(false))) => {
                self.wrong_value += 1;
                "accepted with a wrong value".to_string()
            }
            (Want::Either, _)
            | (Want::Accept, Got::Accept(_))
            | (Want::Reject, Got::Reject(_) | Got::Unsupported(_)) => {
                self.correct += 1;
                return;
            }
            (Want::Accept, Got::Reject(e)) => {
                self.wrong_reject += 1;
                format!("wrong reject: {e}")
            }
            (Want::Accept, Got::Unsupported(e)) => {
                self.unsupported += 1;
                *self.unsupported_why.entry(e.clone()).or_default() += 1;
                format!("unsupported: {e}")
            }
            (Want::Reject, Got::Accept(_)) => {
                self.wrong_accept += 1;
                "wrong accept".to_string()
            }
        };
        let line = format!("{} {} {}: {failure}", self.suite, self.lib, path.display());
        self.failures.push(line.replace('\n', " "));
    }

    fn csv(&self) -> String {
        let mut notes = Vec::new();
        if self.wrong_value > 0 {
            notes.push(format!("{} accepted with a wrong value", self.wrong_value));
        }
        if !self.unsupported_why.is_empty() {
            let why: Vec<String> = self
                .unsupported_why
                .iter()
                .map(|(e, n)| format!("{n} {e}"))
                .collect();
            notes.push(format!("unsupported: {}", why.join(" + ")));
        }
        notes.push(self.note.clone());
        let note = notes.join("; ");
        format!(
            "{},{},{},{},{},{},{},{},{}",
            self.suite,
            self.lib,
            self.cases,
            self.correct,
            self.wrong_accept,
            self.wrong_reject,
            self.unsupported,
            self.panics,
            note.trim_end_matches("; ").replace(',', ";")
        )
    }
}

/// Runs every conformance suite, writes `results/suites.csv` and
/// `results/suites-failures.txt`, prints a summary. The suites take seconds
/// in-process, so `quick` runs them whole too.
pub fn suites(quick: bool) {
    let _ = quick;
    let dir = crate::suites_dir();
    let registry = primateria::registry();
    // Panics are counted per case; the default hook would flood stderr.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut tallies = Vec::new();
    tallies.extend(png_suite(&registry, &dir.join("pngsuite")));
    tallies.extend(json_suite(
        &registry,
        &dir.join("JSONTestSuite/test_parsing"),
    ));
    tallies.extend(toml_suite(&registry, &dir.join("toml-test/tests")));
    tallies.extend(yaml_suite(&registry, &dir.join("yaml-test-suite")));
    std::panic::set_hook(hook);

    let mut csv = format!("{HEADER}\n");
    let mut failures = String::new();
    eprintln!("suite            lib         cases correct w_accept w_reject unsupp panics");
    for t in &tallies {
        csv.push_str(&t.csv());
        csv.push('\n');
        for f in &t.failures {
            failures.push_str(f);
            failures.push('\n');
        }
        eprintln!(
            "{:<16} {:<11} {:>5} {:>7} {:>8} {:>8} {:>6} {:>6}  {}",
            t.suite,
            t.lib,
            t.cases,
            t.correct,
            t.wrong_accept,
            t.wrong_reject,
            t.unsupported,
            t.panics,
            if t.wrong_value > 0 {
                format!("{} wrong values", t.wrong_value)
            } else {
                String::new()
            }
        );
    }
    let out = crate::results_dir();
    std::fs::create_dir_all(&out).expect("create results dir");
    std::fs::write(out.join("suites.csv"), csv).expect("write suites.csv");
    std::fs::write(out.join("suites-failures.txt"), failures).expect("write suites-failures.txt");
    eprintln!("→ {}", out.join("suites.csv").display());
}

/// Files under `dir` with extension `ext`, sorted; empty (with a warning) if `dir` is missing.
fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        eprintln!("{}: missing, run compare/fetch.sh", dir.display());
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    paths.sort();
    paths
}

fn guarded<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

/// Primateria's answer; `check` looks at the decoded object.
fn primateria_got(
    registry: &Registry,
    bytes: &[u8],
    id: FormatId,
    check: impl FnOnce(&Object) -> Option<bool>,
) -> Got {
    guarded(
        || match registry.decode_from(bytes, id, &Limits::default()) {
            Ok(object) => Got::Accept(check(&object)),
            Err(Error::UnsupportedFeature(e)) => Got::Unsupported(e.to_string()),
            Err(e) => Got::Reject(e.to_string()),
        },
    )
    .unwrap_or(Got::Panic)
}

/// The competitor's answer; `check` looks at the decoded value.
fn other_got<T, E: std::fmt::Display>(
    decode: impl FnOnce() -> Result<T, E>,
    check: impl FnOnce(&T) -> Option<bool>,
) -> Got {
    guarded(|| match decode() {
        Ok(value) => Got::Accept(check(&value)),
        Err(e) => Got::Reject(e.to_string()),
    })
    .unwrap_or(Got::Panic)
}

fn png_suite(registry: &Registry, dir: &Path) -> Vec<Tally> {
    let (mut primateria, mut other) = (
        Tally::new("PngSuite", "primateria"),
        Tally::new("PngSuite", "image"),
    );
    let (mut compared, mut same) = (0, 0);
    for path in files(dir, "png") {
        let bytes = std::fs::read(&path).expect("read suite file");
        let corrupt = path.file_name().unwrap().to_string_lossy().starts_with('x');
        let want = if corrupt { Want::Reject } else { Want::Accept };
        let mut primateria_rgba = None;
        let got = primateria_got(registry, &bytes, FormatId::Png, |o| {
            primateria_rgba = o
                .as_image()
                .and_then(|i| i.buffer.to_format(PixelFormat::Rgba8).ok())
                .map(|b| b.data.clone());
            None
        });
        primateria.add(&path, want, got);
        let mut image_rgba = None;
        let got = other_got(
            || image::load_from_memory_with_format(&bytes, image::ImageFormat::Png),
            |i| {
                // to_rgba8 rounds 16-bit samples with (v + 128) / 257, as Primateria does.
                image_rgba = Some(i.to_rgba8().into_raw());
                None
            },
        );
        other.add(&path, want, got);
        if let (false, Some(a), Some(b)) = (corrupt, &primateria_rgba, &image_rgba) {
            compared += 1;
            if a == b {
                same += 1;
            } else {
                primateria.failures.push(format!(
                    "PngSuite primateria {}: RGBA8 differs from image",
                    path.display()
                ));
            }
        }
    }
    primateria.note = format!("RGBA8 equal to image on {same} of {compared} valid files both decode");
    other.note = "accept/reject only".into();
    vec![primateria, other]
}

fn json_suite(registry: &Registry, dir: &Path) -> Vec<Tally> {
    let (mut primateria, mut other) = (
        Tally::new("JSONTestSuite", "primateria"),
        Tally::new("JSONTestSuite", "serde_json"),
    );
    for path in files(dir, "json") {
        let bytes = std::fs::read(&path).expect("read suite file");
        let name = path.file_name().unwrap().to_string_lossy();
        let want = match &name[..2] {
            "y_" => Want::Accept,
            "n_" => Want::Reject,
            _ => Want::Either,
        };
        primateria.add(
            &path,
            want,
            primateria_got(registry, &bytes, FormatId::Json, |_| None),
        );
        let got = other_got(|| serde_json::from_slice::<Json>(&bytes), |_| None);
        other.add(&path, want, got);
    }
    for t in [&mut primateria, &mut other] {
        t.note = "accept/reject only (the suite has no expected values); i_ cases count as correct"
            .into();
    }
    primateria.note += "; duplicate keys are refused by design";
    vec![primateria, other]
}

fn toml_suite(registry: &Registry, dir: &Path) -> Vec<Tally> {
    let (mut primateria, mut other) = (
        Tally::new("toml-test 1.0", "primateria"),
        Tally::new("toml-test 1.0", "toml"),
    );
    let Ok(list) = std::fs::read_to_string(dir.join("files-toml-1.0.0")) else {
        eprintln!("{}: missing, run compare/fetch.sh", dir.display());
        return Vec::new();
    };
    let v11 = std::fs::read_to_string(dir.join("files-toml-1.1.0")).unwrap_or_default();
    let mut valid_in_v11 = 0;
    for rel in list.lines().filter(|l| l.ends_with(".toml")) {
        let path = dir.join(rel);
        let bytes = std::fs::read(&path).expect("read suite file");
        let want = if rel.starts_with("valid/") {
            Want::Accept
        } else {
            Want::Reject
        };
        primateria.add(
            &path,
            want,
            primateria_got(registry, &bytes, FormatId::Toml, |_| None),
        );
        let before = other.wrong_accept;
        let got = other_got(
            || match std::str::from_utf8(&bytes) {
                Ok(text) => toml::from_str::<toml::Table>(text).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            },
            |_| None,
        );
        other.add(&path, want, got);
        if other.wrong_accept > before && !v11.lines().any(|l| l == rel) {
            valid_in_v11 += 1;
        }
    }
    primateria.note = "accept/reject only".into();
    other.note = format!(
        "accept/reject only; toml 1.x implements TOML 1.1: {valid_in_v11} of its wrong accepts are not invalid in 1.1"
    );
    vec![primateria, other]
}

/// Every `in.yaml` under `<id>/` or `<id>/<nn>/`, sorted.
fn yaml_cases(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        eprintln!("{}: missing, run compare/fetch.sh", dir.display());
        return Vec::new();
    };
    let mut cases = Vec::new();
    for id in entries.flatten().map(|e| e.path()) {
        let name = id.file_name().unwrap().to_string_lossy().into_owned();
        // `name/` and `tags/` only link to the ids, and Linux follows the links.
        if name.len() != 4 || matches!(&*name, ".git" | "name" | "tags") || !id.is_dir() {
            continue;
        }
        if id.join("in.yaml").is_file() {
            cases.push(id.clone());
        }
        for sub in std::fs::read_dir(&id).into_iter().flatten().flatten() {
            if sub.path().join("in.yaml").is_file() {
                cases.push(sub.path());
            }
        }
    }
    cases.sort();
    cases
}

fn yaml_suite(registry: &Registry, dir: &Path) -> Vec<Tally> {
    let (mut primateria, mut other) = (
        Tally::new("yaml-test-suite", "primateria"),
        Tally::new("yaml-test-suite", "serde_yaml"),
    );
    let (mut checked, mut cases) = (0, 0);
    for case in yaml_cases(dir) {
        let path = case.join("in.yaml");
        let bytes = std::fs::read(&path).expect("read suite file");
        let want = if case.join("error").exists() {
            Want::Reject
        } else {
            Want::Accept
        };
        // in.json holds one JSON value per document of the stream.
        let expected: Option<Vec<Json>> = std::fs::read(case.join("in.json")).ok().and_then(|j| {
            serde_json::Deserializer::from_slice(&j)
                .into_iter::<Json>()
                .collect::<Result<_, _>>()
                .ok()
        });
        cases += 1;
        checked += usize::from(expected.is_some() && matches!(want, Want::Accept));
        let got = primateria_got(registry, &bytes, FormatId::Yaml, |o| {
            let docs = expected.as_ref()?;
            Some(match (o.as_data(), docs.as_slice()) {
                (Some(v), []) => *v == Value::Null,
                (Some(v), [doc]) => primateria_eq(v, doc),
                _ => false,
            })
        });
        primateria.add(&path, want, got);
        let got = other_got(
            || serde_yaml::from_slice::<serde_yaml::Value>(&bytes),
            |v| {
                let docs = expected.as_ref()?;
                Some(match docs.as_slice() {
                    [] => v.is_null(),
                    [doc] => yaml_eq(v, doc),
                    _ => false,
                })
            },
        );
        other.add(&path, want, got);
    }
    let note = format!(
        "values checked against in.json on {checked} of {cases} cases; the rest accept/reject only"
    );
    primateria.note = note.clone();
    other.note = format!("{note}; a multi-document stream is an error in serde_yaml::from_slice");
    vec![primateria, other]
}

fn number_eq(n: &serde_json::Number, int: Option<i64>, float: f64) -> bool {
    (int.is_some() && n.as_i64() == int) || n.as_f64() == Some(float)
}

/// Primateria value equals the suite's expected JSON value.
fn primateria_eq(v: &Value, j: &Json) -> bool {
    match (v, j) {
        (Value::Null, Json::Null) => true,
        (Value::Bool(a), Json::Bool(b)) => a == b,
        (Value::Int(a), Json::Number(n)) => number_eq(n, Some(*a), *a as f64),
        (Value::Float(a), Json::Number(n)) => number_eq(n, None, *a),
        (Value::String(a) | Value::DateTime(a), Json::String(b)) => a == b,
        (Value::Array(a), Json::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| primateria_eq(x, y))
        }
        (Value::Map(a), Json::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, x)| b.get(&**k).is_some_and(|y| primateria_eq(x, y)))
        }
        _ => false,
    }
}

/// serde_yaml value equals the suite's expected JSON value; scalar keys
/// compare by their text, tags are ignored.
fn yaml_eq(v: &serde_yaml::Value, j: &Json) -> bool {
    use serde_yaml::Value as Y;
    match (v, j) {
        (Y::Tagged(t), _) => yaml_eq(&t.value, j),
        (Y::Null, Json::Null) => true,
        (Y::Bool(a), Json::Bool(b)) => a == b,
        (Y::Number(a), Json::Number(n)) => a.as_f64().is_some_and(|f| number_eq(n, a.as_i64(), f)),
        (Y::String(a), Json::String(b)) => a == b,
        (Y::Sequence(a), Json::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| yaml_eq(x, y))
        }
        (Y::Mapping(a), Json::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(k, x)| {
                    let key = match k {
                        Y::String(s) => s.clone(),
                        Y::Number(n) => n.to_string(),
                        Y::Bool(b) => b.to_string(),
                        _ => return false,
                    };
                    b.get(&key).is_some_and(|y| yaml_eq(x, y))
                })
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tally_sorts_answers() {
        let mut t = Tally::new("s", "primateria");
        let p = Path::new("p");
        t.add(p, Want::Accept, Got::Accept(None));
        t.add(p, Want::Accept, Got::Accept(Some(false)));
        t.add(p, Want::Accept, Got::Unsupported("tags".into()));
        t.add(p, Want::Accept, Got::Reject("bad".into()));
        t.add(p, Want::Reject, Got::Unsupported("tags".into()));
        t.add(p, Want::Reject, Got::Accept(None));
        t.add(p, Want::Either, Got::Reject("bad".into()));
        t.add(p, Want::Either, Got::Panic);
        let counts = (
            t.cases,
            t.correct,
            t.wrong_accept,
            t.wrong_reject,
            t.unsupported,
            t.panics,
            t.wrong_value,
        );
        assert_eq!(counts, (8, 3, 1, 1, 1, 1, 1));
        assert_eq!(t.failures.len(), 5);
        assert_eq!(
            t.csv(),
            "s,primateria,8,3,1,1,1,1,1 accepted with a wrong value; unsupported: 1 tags"
        );
    }

    #[test]
    fn values_compare_with_json() {
        let j: Json = serde_json::from_str(r#"{"a": [1, 2.5, "x", null, true]}"#).unwrap();
        let v = Value::Map(vec![(
            "a".into(),
            Value::Array(vec![
                Value::Int(1),
                Value::Float(2.5),
                Value::String("x".into()),
                Value::Null,
                Value::Bool(true),
            ]),
        )]);
        assert!(primateria_eq(&v, &j));
        assert!(!primateria_eq(&Value::Int(2), &serde_json::json!(1)));
        let y: serde_yaml::Value = serde_yaml::from_str("a: [1, 2.5, x, null, true]").unwrap();
        assert!(yaml_eq(&y, &j));
        let y: serde_yaml::Value = serde_yaml::from_str("1: a").unwrap();
        assert!(yaml_eq(&y, &serde_json::json!({"1": "a"})));
    }
}
