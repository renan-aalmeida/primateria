//! Speed rows for the document class: the text of a book of 76,052 words in
//! each format, against the popular crate that reads it.
//!
//! The crates give the text; Primateria gives a document of paragraphs, and
//! for MOBI reads the HTML that the `mobi` crate leaves as it is. Before
//! timing, both texts are compared, spaces apart.

use mail_parser::MessageParser;
use mobi::Mobi;
use primateria::{EncodeOptions, FormatId, Limits, Object, Registry};
use rtf_parser::RtfDocument;

use crate::{measure, read_input, Measurement, Row};

type Read = fn(&[u8]) -> String;

const INPUT: &str = "book";
/// Format, the crate that reads it, how, and what it does less of.
const FILES: [(FormatId, &str, Read, &str); 4] = [
    (
        FormatId::Pdf,
        "pdf-extract",
        |b| pdf_extract::extract_text_from_mem(b).unwrap(),
        "",
    ),
    (
        FormatId::Rtf,
        "rtf-parser",
        |b| {
            let text = std::str::from_utf8(b).unwrap();
            RtfDocument::try_from(text).unwrap().get_text()
        },
        "rtf-parser puts nothing between paragraphs and loses the second of two accented letters in a row",
    ),
    (
        FormatId::Mobi,
        "mobi",
        |b| {
            let book = Mobi::new(b.to_vec()).unwrap();
            book.content_as_string_lossy()
        },
        "mobi leaves the HTML unread",
    ),
    (
        FormatId::Eml,
        "mail-parser",
        |b| {
            let message = MessageParser::default().parse(b).unwrap();
            message.body_text(0).unwrap().into_owned()
        },
        "",
    ),
];

/// Measures every document case; `quick` only checks that the code runs.
pub fn run(quick: bool) -> Vec<Row> {
    let reg = primateria::registry();
    let limits = Limits::default();
    let mut rows = Vec::new();
    for (id, lib, read, less) in FILES {
        let name = id.as_str();
        let bytes = read_input(&format!("documents/{INPUT}.{name}"));
        let row = |lib: &str, m: &Measurement| {
            let size = bytes.len();
            Row::new(
                "document",
                name,
                "decode",
                INPUT,
                size,
                size as u64,
                "B",
                lib,
                m,
            )
        };
        let ours = reg
            .decode_from(&bytes, id, &limits)
            .expect("primateria decodes the book");
        let mut note = same_text(&text(&reg, &ours), &read(&bytes));
        if note != "same text" {
            eprintln!("{name}: primateria and {lib}: {note}");
        }
        if !less.is_empty() {
            note = format!("{note}; {less}");
        }
        let m = measure(quick, || reg.decode_from(&bytes, id, &limits).unwrap());
        rows.push(row("primateria", &m).note(note));
        let m = measure(quick, || read(&bytes));
        rows.push(row(lib, &m));
    }
    rows
}

/// The text of what Primateria read, by its own plain-text encoder.
fn text(reg: &Registry, document: &Object) -> String {
    let encoder = reg.encoder(FormatId::Text).expect("text encoder");
    let bytes = encoder.encode(document, &EncodeOptions::default());
    String::from_utf8(bytes.expect("text of the book")).unwrap()
}

/// Whether both end in the same text, without its spaces. What is before it
/// (the title and addresses of a message) and tags of HTML do not count.
fn same_text(ours: &str, theirs: &str) -> String {
    let theirs = theirs
        .split('<')
        .flat_map(|part| part.split_once('>').map_or(part, |(_, text)| text).chars());
    let letters = |c: &char| !c.is_whitespace();
    let ours: Vec<char> = ours.chars().filter(letters).collect();
    let theirs: Vec<char> = theirs.filter(letters).collect();
    let same = ours.iter().rev().zip(theirs.iter().rev());
    let count = same.take_while(|(a, b)| a == b).count();
    if count == theirs.len() && count > 0 {
        "same text".into()
    } else {
        format!(
            "DIFFERENT text: the last {count} letters of {} and {} are the same",
            ours.len(),
            theirs.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_compared_without_tags_and_from_the_end() {
        assert_eq!(same_text("Title a b", "<p><b>a</b>\n b</p>"), "same text");
        assert_eq!(
            same_text("a x b", "a y b"),
            "DIFFERENT text: the last 1 letters of 3 and 3 are the same"
        );
        assert!(same_text("a", "").starts_with("DIFFERENT"));
    }
}
