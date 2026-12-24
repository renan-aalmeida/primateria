//! Synthetic corpus (`tests/corpus`, made by `generate.sh`) that tracks which
//! real-world variants convert. When a format fix lands, the test names the
//! file to `git mv` from `unsupported/` to `ok/`.
//!
//! Every `ok/` file must decode and convert to every same-class format with an
//! encoder, keeping what that class promises: image size, audio samples, data
//! values on a round trip through the source format. Audio and data targets may
//! refuse with `WouldLoseData`; that is a refusal, not a loss.

// The corpus holds every format, so it only runs with every format compiled in.
#![cfg(all(
    feature = "png",
    feature = "webp",
    feature = "jpeg",
    feature = "bmp",
    feature = "gif",
    feature = "tiff",
    feature = "ico",
    feature = "icns",
    feature = "pnm",
    feature = "qoi",
    feature = "tga",
    feature = "pcx",
    feature = "psd",
    feature = "svg",
    feature = "wav",
    feature = "aiff",
    feature = "flac",
    feature = "mp3",
    feature = "vorbis",
    feature = "au",
    feature = "m4a",
    feature = "aac",
    feature = "opus",
    feature = "mka",
    feature = "json",
    feature = "yaml",
    feature = "toml",
    feature = "ini",
    feature = "srt",
    feature = "vtt",
    feature = "ass",
    feature = "vcf",
    feature = "ics",
    feature = "csv",
    feature = "tsv",
    feature = "xml",
    feature = "jsonl",
    feature = "json5",
    feature = "msgpack",
    feature = "cbor",
    feature = "bson",
    feature = "plist",
    feature = "xlsx",
    feature = "ods",
    feature = "xls"
))]

use primateria::{
    apply_orientation, registry, Class, EncodeOptions, Error, FormatId, Limits, Object, Registry,
};
use std::path::{Path, PathBuf};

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

fn name(path: &Path) -> String {
    path.file_name().unwrap().to_string_lossy().into_owned()
}

/// The source format, with the file extension as the hint, as the CLI does.
fn source(reg: &Registry, path: &Path, bytes: &[u8]) -> Option<FormatId> {
    let hint = path
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(FormatId::from_name);
    reg.detect(bytes, hint)
}

/// The target `generate.sh` classifies a file with.
fn main_target(class: Class) -> FormatId {
    match class {
        Class::Image => FormatId::Png,
        Class::Audio => FormatId::Wav,
        Class::Document => FormatId::Html,
        Class::Font => FormatId::Ttf,
        _ => FormatId::Yaml,
    }
}

/// What a conversion must keep, by class.
fn survives(
    reg: &Registry,
    original: &Object,
    from: FormatId,
    to: FormatId,
    out: &[u8],
) -> Result<(), String> {
    let decoded = reg
        .decode_from(out, to, &Limits::default())
        .map_err(|e| format!("output does not decode: {e:?}"))?;
    match (original, &decoded) {
        (Object::Image(original), Object::Image(decoded)) => {
            let upright = apply_orientation(original.clone()).map_err(|e| format!("{e:?}"))?;
            let size = |b: &primateria::ImageBuffer| (b.width, b.height);
            if size(&upright.buffer) != size(&decoded.buffer) {
                return Err(format!(
                    "size changed from {:?} to {:?}",
                    size(&upright.buffer),
                    size(&decoded.buffer)
                ));
            }
        }
        // The lossless encoders give the samples back exactly; MP3 gives back
        // the shape, its gapless tag keeping the sample count, and so does M4A
        // for 8-bit samples, which it holds as 16-bit ones.
        (Object::Audio(original), Object::Audio(decoded)) => {
            let shape = |a: &primateria::Audio| {
                (a.buffer.sample_rate, a.buffer.channels, a.buffer.frames())
            };
            let widened = to == FormatId::M4a && original.buffer.samples.bits() == 8;
            let kept = if to == FormatId::Mp3 || widened {
                shape(original) == shape(decoded)
            } else {
                original.buffer == decoded.buffer
            };
            if !kept {
                return Err(format!(
                    "audio changed: {:?} -> {:?} (rate, channels, frames), or its samples",
                    shape(original),
                    shape(decoded)
                ));
            }
        }
        (Object::Data(original), Object::Data(decoded)) => {
            // These share one value model, so they convert to each other
            // unchanged or refuse (byte strings in text, a JSON Lines top
            // level that is not a list); other pairs may legitimately reshape
            // (CSV strings, XML `#text`, TOML datetimes). CBOR's tag-0
            // datetimes would become text, so the corpus CBOR file has none.
            let model = |id| {
                matches!(
                    id,
                    FormatId::Json
                        | FormatId::Yaml
                        | FormatId::Jsonl
                        | FormatId::Msgpack
                        | FormatId::Cbor
                )
            };
            let same_model = model(from) && model(to);
            if (from == to || same_model) && original != decoded {
                return Err("value changed".into());
            }
        }
        // Each document format lays a document out its own way; read back by
        // its own decoder, a document is unchanged. Except PDF: pages do not say
        // what is a table or where a paragraph ends.
        (Object::Document(original), Object::Document(decoded)) => {
            if from == to && to != FormatId::Pdf && original != decoded
                || original.blocks.is_empty() != decoded.blocks.is_empty()
            {
                return Err("document changed".into());
            }
        }
        // Only the checksums in `head` may change; the signature is left out.
        (Object::Font(original), Object::Font(decoded)) => {
            let kept = |font: &primateria::Font| {
                let mut tables = font.tables.clone();
                tables.retain(|(tag, _)| ![b"DSIG", b"head"].contains(&tag));
                tables
            };
            if original.flavor != decoded.flavor || kept(original) != kept(decoded) {
                return Err("font changed".into());
            }
        }
        _ => return Err(format!("decoded as {} instead", decoded.class())),
    }
    Ok(())
}

#[test]
fn corpus() {
    let reg = registry();
    let limits = Limits::default();
    let opts = EncodeOptions::default();
    let mut failures = Vec::new();
    let (mut converted, mut total) = (0, 0);

    for path in files("ok") {
        total += 1;
        let file = name(&path);
        let bytes = std::fs::read(&path).expect("read file");
        let Some(from) = source(&reg, &path, &bytes) else {
            failures.push(format!("{file}: no format recognizes it"));
            continue;
        };
        let original = match reg.decode_from(&bytes, from, &limits) {
            Ok(object) => object,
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
        let class = from.class();
        let targets = reg
            .formats()
            .into_iter()
            .filter(|to| to.class() == class && reg.encoder(*to).is_some());
        for to in targets {
            match reg.convert_from(&bytes, from, to, &limits, &opts) {
                Ok(out) => {
                    if let Err(why) = survives(&reg, &original, from, to, &out) {
                        failures.push(format!("{file} -> {to}: {why}"));
                    }
                }
                Err(Error::WouldLoseData(_)) if class != Class::Image => {}
                // Icons come in fixed sizes.
                Err(Error::UnsupportedFeature(_)) if to == FormatId::Icns => {}
                Err(e) => failures.push(format!("{file}: convert to {to} failed: {e:?}")),
            }
        }
    }

    for path in files("unsupported") {
        total += 1;
        let file = name(&path);
        let bytes = std::fs::read(&path).expect("read file");
        let Some(from) = source(&reg, &path, &bytes) else {
            failures.push(format!("{file}: no format recognizes it"));
            continue;
        };
        match reg.convert_from(&bytes, from, main_target(from.class()), &limits, &opts) {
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
