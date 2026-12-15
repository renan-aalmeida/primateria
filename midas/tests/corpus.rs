//! Synthetic corpus (`tests/corpus`, made by `generate.sh`) that tracks which
//! real-world variants convert. When a format fix lands, the test names the
//! file to `git mv` from `unsupported/` to `ok/`.

// The corpus holds every format, so it only runs with every format compiled in.
#![cfg(all(
    feature = "png",
    feature = "webp",
    feature = "jpeg",
    feature = "bmp",
    feature = "gif",
    feature = "tiff",
    feature = "ico",
    feature = "pnm",
    feature = "qoi",
    feature = "tga",
    feature = "wav",
    feature = "aiff",
    feature = "yaml",
    feature = "toml",
    feature = "csv",
    feature = "xml"
))]

use midas::{registry, Error, FormatId};
use std::path::PathBuf;

fn files(dir: &str) -> Vec<PathBuf> {
    let path = format!(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/corpus/{}"),
        dir
    );
    // Git drops empty folders, so `unsupported/` is missing once every file converts.
    let entries = match std::fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => panic!("read {path}: {e}"),
    };
    let mut out: Vec<PathBuf> = entries
        .map(|entry| entry.expect("dir entry").path())
        .filter(|p| p.is_file())
        .collect();
    out.sort();
    out
}

fn name(path: &std::path::Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

fn dimensions(bytes: &[u8]) -> (u32, u32) {
    let object = registry()
        .decode(bytes, &Default::default())
        .expect("decode");
    let buffer = &object.as_image().expect("image").buffer;
    (buffer.width, buffer.height)
}

#[test]
fn corpus() {
    let reg = registry();
    let mut failures = Vec::new();
    let (mut converted, mut total) = (0, 0);

    for path in files("ok") {
        total += 1;
        let file = name(&path);
        let bytes = std::fs::read(&path).expect("read file");
        let png = match reg.convert(&bytes, FormatId::Png) {
            Ok(png) => png,
            Err(Error::UnsupportedFeature(why)) => {
                failures.push(format!(
                    "{file}: no longer converts ({why}); `git mv tests/corpus/ok/{file} tests/corpus/unsupported/`"
                ));
                continue;
            }
            Err(e) => {
                failures.push(format!("{file}: expected ok, got {e:?}"));
                continue;
            }
        };
        converted += 1;
        let original = dimensions(&bytes);
        if dimensions(&png) != original {
            failures.push(format!(
                "{file}: PNG round trip changed size from {original:?}"
            ));
        }
        // Conversion stays within a class, so only same-class targets apply.
        let class = reg
            .probe(&bytes)
            .expect("it converted, so it probes")
            .class();
        for to in reg.formats().into_iter().filter(|to| to.class() == class) {
            if let Err(e) = reg.convert(&bytes, to) {
                failures.push(format!("{file}: convert to {to:?} failed: {e:?}"));
            }
        }
    }

    for path in files("unsupported") {
        total += 1;
        let file = name(&path);
        let bytes = std::fs::read(&path).expect("read file");
        match reg.convert(&bytes, FormatId::Png) {
            Err(Error::UnsupportedFeature(_)) => {}
            Ok(_) => {
                converted += 1;
                failures.push(format!(
                    "{file}: now converts; `git mv tests/corpus/unsupported/{file} tests/corpus/ok/`"
                ));
            }
            Err(e) => failures.push(format!("{file}: expected UnsupportedFeature, got {e:?}")),
        }
    }

    println!(
        "corpus: {converted}/{total} files convert ({}%)",
        converted * 100 / total
    );
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
