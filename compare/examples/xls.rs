//! Speed rows for XLS, against calamine: `results/speed-xls.csv`.
//!
//! On its own because calamine turns on zlib-rs in `flate2` and more encodings
//! in `quick-xml`. In the same program they would change what `image` and
//! `quick-xml` do in the other cases.
//! `cargo run --release --example xls -- [--quick]`

use std::io::Cursor;

use calamine::{Data, Reader, Xls};
use primateria::{FormatId, Limits, Object};
use primateria_compare::speed::data::to_json;
use primateria_compare::{measure, read_input, write_csv, Measurement, Row};
use serde_json::Value as Json;

fn main() {
    let quick = std::env::args().any(|arg| arg == "--quick");
    let rows: Vec<Row> = ["records-1k", "records-50k"]
        .into_iter()
        .flat_map(|input| xls(input, quick))
        .collect();
    let path = write_csv("speed-xls.csv", &rows).expect("write csv");
    eprintln!("xls: {} rows → {}", rows.len(), path.display());
}

/// Decode rows for the workbook, which holds the cells of the CSV.
fn xls(input: &str, quick: bool) -> [Row; 2] {
    let bytes = read_input(&format!("data/{input}.xls"));
    let reg = primateria::registry();
    let ours = || {
        reg.decode_from(&bytes, FormatId::Xls, &Limits::default())
            .unwrap()
    };
    let theirs = || {
        let mut book = Xls::new(Cursor::new(&bytes[..])).unwrap();
        book.worksheet_range("records").unwrap()
    };
    let (object, range) = (ours(), theirs());
    let Object::Data(value) = &object else {
        panic!("xls decoded to a non-data object")
    };
    let cell = |cell: &Data| match cell {
        Data::Int(i) => Json::from(*i),
        // Primateria gives whole numbers as integers.
        Data::Float(f) if f.fract() == 0.0 => Json::from(*f as i64),
        Data::Float(f) => Json::from(*f),
        Data::Bool(b) => Json::from(*b),
        other => Json::from(other.to_string()),
    };
    let mut lines = range.rows();
    let names: Vec<String> = lines.next().unwrap().iter().map(Data::to_string).collect();
    let want: Json = lines
        .map(|line| -> Json { names.iter().cloned().zip(line.iter().map(cell)).collect() })
        .collect();
    let note = if to_json(value) == want {
        "same values"
    } else {
        eprintln!("xls {input}: primateria and calamine read different values");
        "values differ"
    };
    let row = |lib: &str, m: &Measurement| {
        let size = bytes.len();
        Row::new(
            "data",
            "xls",
            "decode",
            input,
            size,
            size as u64,
            "B",
            lib,
            m,
        )
    };
    [
        row("primateria", &measure(quick, ours)).note(note),
        row("calamine", &measure(quick, theirs)).note("calamine gives rows of cells; not records"),
    ]
}
