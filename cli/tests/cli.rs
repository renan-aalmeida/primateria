//! Binary integration tests: they spawn the built `midas` executable.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_midas");

fn fixture() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/lossless.webp"
    ))
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("spawn midas")
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("exit code")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A file in the temp directory that is removed when the guard drops.
struct TempPath(PathBuf);

impl TempPath {
    fn new(name: &str) -> Self {
        TempPath(std::env::temp_dir().join(format!("midas-cli-test-{}-{name}", std::process::id())))
    }

    fn as_str(&self) -> &str {
        self.0.to_str().expect("utf-8 temp path")
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn assert_same_rgba_as_fixture(png: &Path) {
    let fixture_bytes = std::fs::read(fixture()).expect("read fixture");
    let png_bytes = std::fs::read(png).expect("read converted png");
    let from_png = image::load_from_memory(&png_bytes)
        .expect("oracle decodes png")
        .to_rgba8();
    let from_webp = image::load_from_memory(&fixture_bytes)
        .expect("oracle decodes webp")
        .to_rgba8();
    assert_eq!(from_png.width(), from_webp.width());
    assert_eq!(from_png.height(), from_webp.height());
    assert_eq!(from_png.as_raw(), from_webp.as_raw());
}

fn lossy_container() -> Vec<u8> {
    let payload = b"not really a lossy bitstream";
    let mut body = Vec::new();
    body.extend_from_slice(b"VP8 ");
    body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    body.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        body.push(0);
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(&body);
    out
}

#[test]
fn probe_prints_webp() {
    let output = run(&["probe", fixture().to_str().unwrap()]);
    assert_eq!(code(&output), 0);
    assert_eq!(stdout(&output), "webp\n");
}

#[test]
fn probe_unknown_input_exits_1() {
    let input = TempPath::new("hello.bin");
    std::fs::write(input.path(), b"hello").unwrap();
    let output = run(&["probe", input.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("unknown"), "{}", stderr(&output));
}

#[test]
fn convert_by_extension_writes_png() {
    let output_path = TempPath::new("by-extension.png");
    let output = run(&["convert", fixture().to_str().unwrap(), output_path.as_str()]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    let bytes = std::fs::read(output_path.path()).expect("output exists");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_same_rgba_as_fixture(output_path.path());
}

#[test]
fn convert_with_to_flag_writes_png() {
    let output_path = TempPath::new("with-to.bin");
    let output = run(&[
        "convert",
        fixture().to_str().unwrap(),
        output_path.as_str(),
        "--to",
        "png",
    ]);
    assert_eq!(code(&output), 0, "{}", stderr(&output));
    assert_same_rgba_as_fixture(output_path.path());
}

#[test]
fn convert_unknown_output_extension_exits_1() {
    let output_path = TempPath::new("unknown.xyz");
    let output = run(&["convert", fixture().to_str().unwrap(), output_path.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("error:"), "{}", stderr(&output));
}

#[test]
fn convert_unknown_to_flag_exits_2() {
    let output_path = TempPath::new("bad-to.png");
    let output = run(&[
        "convert",
        fixture().to_str().unwrap(),
        output_path.as_str(),
        "--to",
        "xyz",
    ]);
    assert_eq!(code(&output), 2);
    assert!(
        stderr(&output).contains("unknown target format"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn convert_missing_input_exits_1() {
    let missing = TempPath::new("nope.webp");
    let output_path = TempPath::new("missing-input.png");
    let output = run(&["convert", missing.as_str(), output_path.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("error:"), "{}", stderr(&output));
}

#[test]
fn convert_lossy_webp_exits_1() {
    let input = TempPath::new("lossy.webp");
    std::fs::write(input.path(), lossy_container()).unwrap();
    let output_path = TempPath::new("lossy.png");
    let output = run(&["convert", input.as_str(), output_path.as_str()]);
    assert_eq!(code(&output), 1);
    assert!(stderr(&output).contains("lossy VP8"), "{}", stderr(&output));
}

#[test]
fn formats_lists_png_and_webp() {
    let output = run(&["formats"]);
    assert_eq!(code(&output), 0);
    assert_eq!(stdout(&output), "png\nwebp\n");
}

#[test]
fn no_arguments_prints_usage() {
    // Plan §4.4: no arguments is `Help` (exit 0), which contradicts §5.4's
    // `no_arguments_exits_2`; the args module contract wins.
    let output = run(&[]);
    assert_eq!(code(&output), 0);
    assert!(stdout(&output).contains("usage"), "{}", stdout(&output));
}

#[test]
fn unknown_command_exits_2() {
    let output = run(&["frobnicate"]);
    assert_eq!(code(&output), 2);
    assert!(stderr(&output).contains("usage"), "{}", stderr(&output));
}
