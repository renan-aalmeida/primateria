//! Spreadsheets and other data as documents, and the tables of documents as data. What
//! CSV has of a file is what its cells should be.

use primateria::{Error, FormatId, Limits};

fn convert(input: &[u8], from: FormatId, to: FormatId) -> Result<Vec<u8>, Error> {
    let options = primateria::EncodeOptions::default();
    primateria::registry().convert_from(input, from, to, &Limits::default(), &options)
}

fn corpus(name: &str) -> Vec<u8> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/corpus/ok/");
    std::fs::read(format!("{path}{name}")).unwrap()
}

#[test]
fn spreadsheets_become_documents_with_the_same_cells() {
    let books = [
        (FormatId::Xlsx, corpus("xlsx-people.xlsx")),
        (FormatId::Xls, corpus("xls-libreoffice.xls")),
        (FormatId::Ods, corpus("ods-libreoffice.ods")),
        (FormatId::Csv, corpus("csv-semicolon.csv")),
        (
            FormatId::Tsv,
            convert(&corpus("csv-comma.csv"), FormatId::Csv, FormatId::Tsv).unwrap(),
        ),
    ];
    for (from, book) in books {
        let cells = convert(&book, from, FormatId::Csv).unwrap();
        assert!(cells.len() > 20, "{from}");
        for to in [
            FormatId::Markdown,
            FormatId::Html,
            FormatId::Docx,
            FormatId::Odt,
            FormatId::Rtf,
        ] {
            let document = convert(&book, from, to).unwrap();
            let after = convert(&document, to, FormatId::Csv).unwrap();
            let [after, before] = [&after, &cells].map(|csv| String::from_utf8_lossy(csv));
            assert_eq!(after, before, "{from} to {to}");
        }
        // Its text comes back as paragraphs.
        let pdf = convert(&book, from, FormatId::Pdf).unwrap();
        let text = convert(&pdf, FormatId::Pdf, FormatId::Text).unwrap();
        let text = String::from_utf8(text).unwrap();
        let cells = String::from_utf8(cells).unwrap();
        for word in cells.split(|c: char| !c.is_alphanumeric()) {
            assert!(text.contains(word), "{from} to pdf: {word}");
        }
    }
}

#[test]
fn tables_of_documents_become_spreadsheets() {
    let page = "<table><tr><th>name</th><th>born</th><th></th></tr>\
        <tr><td>Ana, <b>Lu</b></td><td rowspan=2>1990</td><td>a<br>b</td></tr>\
        <tr><td>Zé \"Z\"</td><td>=1+1</td></tr></table>";
    let cells = "name,born,C\r\n\"Ana, Lu\",1990,\"a\nb\"\r\n\"Zé \"\"Z\"\"\",,=1+1\r\n";
    for from in [
        FormatId::Html,
        FormatId::Markdown,
        FormatId::Docx,
        FormatId::Odt,
    ] {
        let document = convert(page.as_bytes(), FormatId::Html, from).unwrap();
        // A row of a Markdown table is one line.
        let cells = match from {
            FormatId::Markdown => cells.replace("\"a\nb\"", "a b"),
            _ => cells.to_owned(),
        };
        let csv = convert(&document, from, FormatId::Csv).unwrap();
        assert_eq!(String::from_utf8(csv).unwrap(), cells, "{from} to csv");
        for to in [FormatId::Xlsx, FormatId::Ods, FormatId::Json] {
            let book = convert(&document, from, to).unwrap();
            let csv = convert(&book, to, FormatId::Csv).unwrap();
            assert_eq!(String::from_utf8(csv).unwrap(), cells, "{from} to {to}");
        }
    }
}

#[test]
fn several_tables_become_several_sheets() {
    let page = b"## Sales\n\n|a|\n|-|\n|1|\n\n## Costs\n\n|b|\n|-|\n|2|\n";
    let book = convert(page, FormatId::Markdown, FormatId::Xlsx).unwrap();
    let json = convert(&book, FormatId::Xlsx, FormatId::Json).unwrap();
    let json: String = String::from_utf8(json)
        .unwrap()
        .split_whitespace()
        .collect();
    assert_eq!(json, r#"{"Sales":[{"a":"1"}],"Costs":[{"b":"2"}]}"#);
    let again = convert(&book, FormatId::Xlsx, FormatId::Markdown).unwrap();
    let names = |page: &[u8]| -> Vec<String> {
        let lines = std::str::from_utf8(page).unwrap().lines();
        let names = lines.filter(|line| line.starts_with('#'));
        names.map(str::to_owned).collect()
    };
    assert_eq!(names(&again), names(page));
    let error = convert(page, FormatId::Markdown, FormatId::Csv).unwrap_err();
    assert!(matches!(error, Error::WouldLoseData(_)));
}

#[test]
fn a_table_too_wide_for_word_is_refused() {
    let csv = |columns: usize| {
        let names: Vec<String> = (0..columns).map(|n| format!("c{n}")).collect();
        format!("{0}\r\n{0}\r\n", names.join(",")).into_bytes()
    };
    assert!(convert(&csv(63), FormatId::Csv, FormatId::Docx).is_ok());
    let error = convert(&csv(64), FormatId::Csv, FormatId::Docx).unwrap_err();
    assert!(matches!(error, Error::WouldLoseData(_)));
    assert!(convert(&csv(64), FormatId::Csv, FormatId::Html).is_ok());
}
