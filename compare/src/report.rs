//! Markdown tables from `results/*.csv`.
//!
//! Lib names: "midas"; a C library reached through Python is prefixed "c:"
//! ("c:pillow", "c:libsndfile"); anything else is a popular Rust crate.

use std::collections::BTreeMap;

use crate::{results_dir, Row, CSV_HEADER};

/// Every speed table, then `reliability::markdown()`.
pub fn markdown() -> String {
    let rows = load_rows();
    let mut out = String::new();
    for class in ["image", "audio", "data"] {
        let class_rows: Vec<&Row> = rows.iter().filter(|r| r.class == class).collect();
        if !class_rows.is_empty() {
            out.push_str(&speed_table(class, &class_rows));
        }
    }
    out.push_str(&crate::reliability::markdown());
    out
}

fn load_rows() -> Vec<Row> {
    let Ok(entries) = std::fs::read_dir(results_dir()) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    let mut rows = Vec::new();
    for path in paths {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut lines = text.lines();
        if lines.next().map(str::trim_end) != Some(CSV_HEADER) {
            continue;
        }
        rows.extend(lines.filter_map(Row::from_csv));
    }
    rows
}

fn throughput(row: &Row) -> f64 {
    row.work as f64 / (row.median_ns.max(1) as f64 / 1e9)
}

fn fmt_speed(row: &Row) -> String {
    let t = throughput(row) / 1e6;
    let unit = match row.work_unit.as_str() {
        "px" => "MP/s",
        "samples" => "M samples/s",
        _ => "MB/s",
    };
    format!("{t:.1} {unit}")
}

/// Midas speed divided by the other's: above 1 Midas is faster.
fn ratio(midas: &Row, other: &Row) -> f64 {
    other.median_ns as f64 / midas.median_ns.max(1) as f64
}

fn fmt_ratio(r: f64) -> String {
    if r >= 1.0 {
        format!("**{r:.2}×**")
    } else {
        format!("{r:.2}×")
    }
}

fn fmt_peak(row: Option<&Row>) -> String {
    match row {
        Some(r) if r.peak_bytes > 0 => format!("{:.1} MB", r.peak_bytes as f64 / 1e6),
        _ => "–".into(),
    }
}

/// Fastest row among `rows` (lowest median time).
fn fastest<'a>(rows: &[&'a Row]) -> Option<&'a Row> {
    rows.iter().copied().min_by_key(|r| r.median_ns)
}

fn geomean(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    Some((xs.iter().map(|x| x.ln()).sum::<f64>() / xs.len() as f64).exp())
}

fn speed_table(class: &str, rows: &[&Row]) -> String {
    // (format, op, input) in first-seen order.
    let mut order: Vec<(String, String, String)> = Vec::new();
    let mut groups: BTreeMap<(String, String, String), Vec<&Row>> = BTreeMap::new();
    for row in rows {
        let key = (row.format.clone(), row.op.clone(), row.input.clone());
        if !groups.contains_key(&key) {
            order.push(key.clone());
        }
        groups.entry(key).or_default().push(row);
    }

    let mut out = format!(
        "\n### Speed: {class}\n\n\
         | Format | Op | Input | Midas | Rust crate | Midas ÷ Rust | C via Python | Midas ÷ C | Peak Midas | Peak Rust | Note |\n\
         |---|---|---|---:|---|---:|---|---:|---:|---:|---|\n"
    );
    let mut vs_rust: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut vs_c: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for key in order {
        let group = &groups[&key];
        let Some(midas) = group.iter().copied().find(|r| r.lib == "midas") else {
            continue;
        };
        let rust: Vec<&Row> = group
            .iter()
            .copied()
            .filter(|r| r.lib != "midas" && !r.lib.starts_with("c:"))
            .collect();
        let c: Vec<&Row> = group.iter().copied().filter(|r| r.lib.starts_with("c:")).collect();
        let rust = fastest(&rust);
        let c = fastest(&c);
        let cell = |other: Option<&Row>| match other {
            Some(o) => (format!("{} ({})", fmt_speed(o), o.lib), fmt_ratio(ratio(midas, o))),
            None => ("–".into(), "–".into()),
        };
        let (rust_cell, rust_ratio) = cell(rust);
        let (c_cell, c_ratio) = cell(c);
        if let Some(o) = rust {
            vs_rust.entry(key.1.clone()).or_default().push(ratio(midas, o));
        }
        if let Some(o) = c {
            vs_c.entry(key.1.clone()).or_default().push(ratio(midas, o));
        }
        let notes: Vec<&str> = group
            .iter()
            .map(|r| r.note.as_str())
            .filter(|n| !n.is_empty())
            .collect();
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |\n",
            key.0,
            key.1,
            key.2,
            fmt_speed(midas),
            rust_cell,
            rust_ratio,
            c_cell,
            c_ratio,
            fmt_peak(Some(midas)),
            fmt_peak(rust),
            notes.join("; ")
        ));
    }
    out.push('\n');
    for (name, map) in [("Rust crates", &vs_rust), ("C via Python", &vs_c)] {
        for (op, xs) in map {
            if let Some(g) = geomean(xs) {
                out.push_str(&format!(
                    "- {class} {op}, Midas ÷ {name}: **{g:.2}×** (geometric mean of {} cases; above 1 Midas is faster)\n",
                    xs.len()
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(lib: &str, ns: u64) -> Row {
        Row {
            class: "image".into(),
            format: "png".into(),
            op: "decode".into(),
            input: "kodim23".into(),
            file_bytes: 1,
            work: 1_000_000,
            work_unit: "px".into(),
            lib: lib.into(),
            median_ns: ns,
            runs: 10,
            peak_bytes: 2_000_000,
            note: String::new(),
        }
    }

    #[test]
    fn table_compares_midas_with_the_fastest_of_each_kind() {
        let rows = [
            row("midas", 20_000_000),
            row("image", 10_000_000),
            row("zune", 5_000_000),
            row("c:pillow", 40_000_000),
        ];
        let refs: Vec<&Row> = rows.iter().collect();
        let table = speed_table("image", &refs);
        assert!(table.contains("| 50.0 MP/s | 200.0 MP/s (zune) | 0.25× |"), "{table}");
        assert!(table.contains("| 25.0 MP/s (c:pillow) | **2.00×** |"), "{table}");
        assert!(table.contains("Midas ÷ Rust crates: **0.25×**"), "{table}");
    }

    #[test]
    fn geomean_of_two_and_eight_is_four() {
        assert!((geomean(&[2.0, 8.0]).unwrap() - 4.0).abs() < 1e-9);
    }
}
