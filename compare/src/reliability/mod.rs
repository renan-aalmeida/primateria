//! Reliability: conformance suites and hostile inputs, Primateria against the popular crate.

mod hostile;
mod suites;

pub use hostile::hostile;
pub use suites::suites;

use primateria::{FormatId, Limits};

/// The popular crate compared with Primateria for `format`: "image",
/// "symphonia", "serde_json", "serde_yaml", "toml", "csv" or "roxmltree".
pub fn competitor(format: &str) -> Option<&'static str> {
    Some(match format {
        "png" | "jpeg" | "webp" | "bmp" | "gif" | "tiff" | "ico" | "pnm" | "qoi" | "tga" => "image",
        "wav" | "aiff" | "flac" | "mp3" | "vorbis" => "symphonia",
        "json" => "serde_json",
        "yaml" => "serde_yaml",
        "toml" => "toml",
        "csv" => "csv",
        "xml" => "roxmltree",
        _ => return None,
    })
}

/// Child process body: decode `path` as `format` with `lib`.
/// `Ok` → exit 0, `Err` → exit 1; a panic exits 101 and an allocation past
/// the cap aborts.
pub fn one(lib: &str, format: &str, path: &str) -> Result<(), String> {
    crate::cap_memory(1 << 30);
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    decode(lib, format, &bytes)
}

/// Decodes `bytes` as `format` with `lib` and drops the result.
fn decode(lib: &str, format: &str, bytes: &[u8]) -> Result<(), String> {
    if lib == "primateria" {
        let id = FormatId::from_name(format).ok_or_else(|| format!("unknown format {format}"))?;
        return primateria::registry()
            .decode_from(bytes, id, &Limits::default())
            .map(drop)
            .map_err(|e| e.to_string());
    }
    if competitor(format) != Some(lib) {
        return Err(format!("no competitor {lib} for {format}"));
    }
    let text = || std::str::from_utf8(bytes).map_err(|e| e.to_string());
    match lib {
        "image" => image::load_from_memory_with_format(bytes, image_format(format))
            .map(drop)
            .map_err(|e| e.to_string()),
        "symphonia" => symphonia_decode(format, bytes),
        "serde_json" => serde_json::from_slice::<serde_json::Value>(bytes)
            .map(drop)
            .map_err(|e| e.to_string()),
        "serde_yaml" => serde_yaml::from_slice::<serde_yaml::Value>(bytes)
            .map(drop)
            .map_err(|e| e.to_string()),
        "toml" => toml::from_str::<toml::Table>(text()?)
            .map(drop)
            .map_err(|e| e.to_string()),
        "csv" => {
            for record in csv::Reader::from_reader(bytes).records() {
                record.map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        _ => roxmltree::Document::parse(text()?)
            .map(drop)
            .map_err(|e| e.to_string()),
    }
}

fn image_format(format: &str) -> image::ImageFormat {
    use image::ImageFormat as F;
    match format {
        "png" => F::Png,
        "jpeg" => F::Jpeg,
        "webp" => F::WebP,
        "bmp" => F::Bmp,
        "gif" => F::Gif,
        "tiff" => F::Tiff,
        "ico" => F::Ico,
        "pnm" => F::Pnm,
        "qoi" => F::Qoi,
        _ => F::Tga,
    }
}

/// Probe, then decode every packet of the default audio track.
fn symphonia_decode(format: &str, bytes: &[u8]) -> Result<(), String> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let source = Box::new(std::io::Cursor::new(bytes.to_vec()));
    let stream = MediaSourceStream::new(source, Default::default());
    let mut hint = Hint::new();
    hint.with_extension(if format == "vorbis" { "ogg" } else { format });
    let mut reader = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?;
    let track = reader
        .default_track(TrackType::Audio)
        .ok_or("no audio track")?;
    let id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("no audio codec parameters")?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| e.to_string())?;
    while let Some(packet) = reader.next_packet().map_err(|e| e.to_string())? {
        if packet.track_id == id {
            decoder.decode(&packet).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Markdown for `report`: the suite and hostile-input tables from
/// `results/suites.csv` and `results/hostile.csv`, or "" if absent.
pub fn markdown() -> String {
    let mut out = String::new();
    if let Some(rows) = read_csv("suites.csv", suites::HEADER) {
        out.push_str(
            "\n### Conformance suites\n\n\
             Correct: valid input accepted (with the expected value where the suite has one), \
             invalid input rejected. Unsupported: Primateria refuses a valid input with \
             `UnsupportedFeature`.\n\n\
             | Suite | Lib | Cases | Correct | Wrong accept | Wrong reject | Unsupported | Panics | Note |\n\
             |---|---|---:|---:|---:|---:|---:|---:|---|\n",
        );
        for f in rows {
            out.push_str(&format!(
                "| {} | {} | {} | {} ({}) | {} | {} | {} | {} | {} |\n",
                f[0],
                f[1],
                f[2],
                f[3],
                percent(&f[3], &f[2]),
                f[4],
                f[5],
                f[6],
                f[7],
                f[8]
            ));
        }
    }
    if let Some(rows) = read_csv("hostile.csv", hostile::HEADER) {
        out.push_str(
            "\n### Hostile inputs\n\n\
             Truncated, byte-flipped and size-field-bombed copies of the test corpus, plus one \
             100 000-deep nesting file per data format, each decoded in a child process with a \
             1 GiB heap cap and a 5 s timeout (a timeout counts only if a second run times out \
             too). Ok and error are both safe outcomes. Max ms is the slowest case, process \
             start included.\n\n\
             | Format | Lib | Cases | Ok | Error | Panic | Timeout | Over memory | Crash | Max ms |\n\
             |---|---|---:|---:|---:|---:|---:|---:|---:|---:|\n",
        );
        for f in rows {
            out.push_str(&format!("| {} |\n", f.join(" | ")));
        }
    }
    out
}

fn percent(part: &str, whole: &str) -> String {
    match (part.parse::<f64>(), whole.parse::<f64>()) {
        (Ok(p), Ok(w)) if w > 0.0 => format!("{:.1}%", 100.0 * p / w),
        _ => "–".into(),
    }
}

/// Rows of `results/name` split on commas, if its first line is `header`.
fn read_csv(name: &str, header: &str) -> Option<Vec<Vec<String>>> {
    let text = std::fs::read_to_string(crate::results_dir().join(name)).ok()?;
    let mut lines = text.lines();
    if lines.next()? != header {
        return None;
    }
    let width = header.split(',').count();
    Some(
        lines
            .map(|l| l.splitn(width, ',').map(String::from).collect::<Vec<_>>())
            .filter(|f| f.len() == width)
            .collect(),
    )
}
