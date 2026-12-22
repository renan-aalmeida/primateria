//! Speed rows for the data class: Primateria against serde_json, serde_yaml, toml,
//! csv, roxmltree (written back with quick-xml), json5 and ical (vCard and
//! iCalendar), on records-1k and records-50k. XLS is `examples/xls.rs`.
//!
//! decode: text → each library's natural tree. encode: each library's own
//! tree → text. Before timing, decode checks that Primateria reads the same values
//! as the crate, and encode checks that both outputs read back (with the
//! crate) as the input; the Primateria row's note says which.

use ical::generator::{Emitter, IcalCalendar, IcalEvent, Property, VcardContact};
use primateria::{EncodeOptions, FormatId, Limits, Object, Value};
use quick_xml::events::{BytesDecl, BytesStart, BytesText, Event};
use quick_xml::Writer;
use serde_json::Value as Json;

use crate::{measure, read_input, Measurement, Row};

/// Measures every data case; `quick` only checks that the code runs.
pub fn run(quick: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    for input in ["records-1k", "records-50k"] {
        let file = |id: FormatId| read_input(&format!("data/{input}.{}", id.as_str()));

        let bytes = file(FormatId::Json);
        rows.extend(case(
            FormatId::Json,
            input,
            &bytes,
            quick,
            ("serde_json", "", "both indent 2"),
            |b| serde_json::from_slice::<Json>(b).unwrap(),
            |t| serde_json::to_string_pretty(t).unwrap().into_bytes(),
            |b| serde_json::from_slice(b).ok(),
        ));

        let bytes = file(FormatId::Yaml);
        rows.extend(case(
            FormatId::Yaml,
            input,
            &bytes,
            quick,
            ("serde_yaml", "", ""),
            |b| serde_yaml::from_slice::<serde_yaml::Value>(b).unwrap(),
            |t| serde_yaml::to_string(t).unwrap().into_bytes(),
            |b| {
                let v: serde_yaml::Value = serde_yaml::from_slice(b).ok()?;
                serde_json::to_value(v).ok()
            },
        ));

        let bytes = file(FormatId::Toml);
        rows.extend(case(
            FormatId::Toml,
            input,
            &bytes,
            quick,
            ("toml", "", ""),
            |b| toml::from_slice::<toml::Table>(b).unwrap(),
            |t| toml::to_string(t).unwrap().into_bytes(),
            |b| {
                let t: toml::Table = toml::from_slice(b).ok()?;
                serde_json::to_value(t).ok()
            },
        ));

        let bytes = file(FormatId::Csv);
        rows.extend(case(
            FormatId::Csv,
            input,
            &bytes,
            quick,
            (
                "csv",
                "csv keeps each row in one buffer and the header once",
                "",
            ),
            |b| csv_read(b).unwrap(),
            csv_write,
            |b| csv_read(b).ok().map(|t| csv_json(&t)),
        ));

        let bytes = file(FormatId::Xml);
        let mut xml = case(
            FormatId::Xml,
            input,
            &bytes,
            quick,
            (
                "roxmltree",
                "roxmltree borrows its text from the input",
                "quick-xml writes the roxmltree tree; both indent 2",
            ),
            |b| roxmltree::Document::parse(std::str::from_utf8(b).unwrap()).unwrap(),
            xml_write,
            |b| {
                let doc = roxmltree::Document::parse(std::str::from_utf8(b).ok()?).ok()?;
                Some(xml_json(&doc))
            },
        );
        xml[1].lib = "quick-xml".into(); // the crate that writes; roxmltree only holds the tree
        rows.extend(xml);

        let bytes = file(FormatId::Json5);
        rows.extend(case(
            FormatId::Json5,
            input,
            &bytes,
            quick,
            ("json5", "", "json5 writes 5.0 as 5"),
            |b| json5_read(b).unwrap(),
            |t| json5::to_string(t).unwrap().into_bytes(),
            |b| json5_read(b).ok(),
        ));

        let bytes = file(FormatId::Vcf);
        rows.extend(case(
            FormatId::Vcf,
            input,
            &bytes,
            quick,
            ("ical", "ical leaves values as text", ""),
            |b| vcf_read(b).unwrap(),
            |cards| {
                cards
                    .iter()
                    .map(Emitter::generate)
                    .collect::<String>()
                    .into_bytes()
            },
            |b| {
                let cards = vcf_read(b).ok()?;
                Some(
                    cards
                        .iter()
                        .map(|card| properties_json(&card.properties))
                        .collect(),
                )
            },
        ));

        let bytes = file(FormatId::Ics);
        rows.extend(case(
            FormatId::Ics,
            input,
            &bytes,
            quick,
            ("ical", "ical leaves values as text", ""),
            |b| ics_read(b).unwrap(),
            |calendars| {
                calendars
                    .iter()
                    .map(Emitter::generate)
                    .collect::<String>()
                    .into_bytes()
            },
            |b| {
                let calendars = ics_read(b).ok()?;
                let events = calendars.iter().flat_map(|calendar| &calendar.events);
                Some(
                    events
                        .map(|event: &IcalEvent| properties_json(&event.properties))
                        .collect(),
                )
            },
        ));
    }
    rows
}

fn json5_read(b: &[u8]) -> Result<Json, json5::Error> {
    json5::from_str(std::str::from_utf8(b).unwrap())
}

fn vcf_read(b: &[u8]) -> Result<Vec<VcardContact>, ical::parser::ParserError> {
    ical::VcardParser::new(b).collect()
}

fn ics_read(b: &[u8]) -> Result<Vec<IcalCalendar>, ical::parser::ParserError> {
    ical::IcalParser::new(b).collect()
}

/// A contact or event as Primateria gives it: parameters are part of the name,
/// and times are in the form of ISO 8601.
fn properties_json(properties: &[Property]) -> Json {
    let entry = |property: &Property| {
        let mut name = property.name.clone();
        for (key, values) in property.params.iter().flatten() {
            name += &format!(";{key}={}", values.join(","));
        }
        let mut value = property.value.clone().unwrap_or_default();
        if name.starts_with("DT") {
            for (at, mark) in [(4, '-'), (7, '-'), (13, ':'), (16, ':')] {
                value.insert(at, mark);
            }
        }
        (name, Json::from(value))
    };
    properties.iter().map(entry).collect()
}

/// Decode and encode rows for one format and input: the crate's, then Primateria's.
/// `lib` is (name, decode note, encode note); `read` decodes with the crate
/// and gives a value to compare, `None` when the crate refuses the text.
#[allow(clippy::too_many_arguments)]
fn case<'a, T>(
    id: FormatId,
    input: &str,
    bytes: &'a [u8],
    quick: bool,
    lib: (&str, &str, &str),
    decode: impl Fn(&'a [u8]) -> T,
    encode: impl Fn(&T) -> Vec<u8>,
    read: impl Fn(&[u8]) -> Option<Json>,
) -> Vec<Row> {
    let (name, decode_note, encode_note) = lib;
    let row = |op: &str, file_bytes: usize, lib: &str, m: &Measurement| {
        Row::new(
            "data",
            id.as_str(),
            op,
            input,
            file_bytes,
            bytes.len() as u64,
            "B",
            lib,
            m,
        )
    };
    let want = read(bytes).unwrap_or_else(|| panic!("{name} cannot read {input}.{id}"));
    let tree = decode(bytes);
    let lib_out = encode(&tree);
    let lib_same = read(&lib_out).as_ref() == Some(&want);

    let mut rows = vec![
        row(
            "decode",
            bytes.len(),
            name,
            &measure(quick, || decode(bytes)),
        )
        .note(decode_note),
        row(
            "encode",
            lib_out.len(),
            name,
            &measure(quick, || encode(&tree)),
        )
        .note(encode_note),
    ];
    let fail = |what: &str, e: primateria::Error| {
        let note = format!("primateria {what} failed: {e}");
        eprintln!("{id} {input}: {note}");
        note
    };

    let reg = primateria::registry();
    let limits = Limits::default();
    let obj = match reg.decode_from(bytes, id, &limits) {
        Ok(obj) => obj,
        Err(e) => {
            rows[0].note = fail("decode", e);
            return rows;
        }
    };
    let Object::Data(value) = &obj else {
        panic!("{id} decoded to a non-data object")
    };
    let same = if to_json(value) == want {
        "same values"
    } else {
        eprintln!("{id} {input}: primateria and {name} read different values");
        "values differ"
    };
    let m = measure(quick, || reg.decode_from(bytes, id, &limits).unwrap());
    rows.push(row("decode", bytes.len(), "primateria", &m).note(same));

    let encoder = reg.encoder(id).expect("encoder");
    let opts = EncodeOptions::default();
    let out = match encoder.encode(&obj, &opts) {
        Ok(out) => out,
        Err(e) => {
            rows[1].note = fail("encode", e);
            return rows;
        }
    };
    let primateria_same = read(&out).as_ref() == Some(&want);
    let note = if primateria_same && lib_same {
        "round trip same".to_string()
    } else {
        let word = |same| if same { "same" } else { "differs" };
        eprintln!(
            "{id} {input}: round trip primateria {} {name} {}",
            word(primateria_same),
            word(lib_same)
        );
        format!(
            "round trip primateria {} {name} {}",
            word(primateria_same),
            word(lib_same)
        )
    };
    let m = measure(quick, || encoder.encode(&obj, &opts).unwrap());
    rows.push(row("encode", out.len(), "primateria", &m).note(note));
    rows
}

/// A Primateria value as serde_json's, to compare with the other crates' trees.
/// Map order is lost: serde_json compares maps by key.
pub fn to_json(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::from(*i),
        Value::Float(f) => Json::from(*f),
        Value::String(s) | Value::DateTime(s) => Json::String(s.to_string()),
        Value::Array(a) => Json::Array(a.iter().map(to_json).collect()),
        Value::Map(m) => Json::Object(m.iter().map(|(k, v)| (k.to_string(), to_json(v))).collect()),
        other => panic!("unknown Primateria value {other:?}"),
    }
}

type CsvTable = (csv::StringRecord, Vec<csv::StringRecord>);

/// Header and every record, in memory.
fn csv_read(b: &[u8]) -> csv::Result<CsvTable> {
    let mut reader = csv::Reader::from_reader(b);
    let header = reader.headers()?.clone();
    let records = reader.records().collect::<csv::Result<_>>()?;
    Ok((header, records))
}

fn csv_write((header, records): &CsvTable) -> Vec<u8> {
    let mut writer = csv::Writer::from_writer(Vec::new());
    writer.write_record(header).unwrap();
    for record in records {
        writer.write_record(record).unwrap();
    }
    writer.into_inner().unwrap()
}

/// Records as maps keyed by the header, every cell a string: Primateria's CSV shape.
fn csv_json((header, records): &CsvTable) -> Json {
    let row = |r: &csv::StringRecord| {
        Json::Object(
            header
                .iter()
                .zip(r)
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    };
    Json::Array(records.iter().map(row).collect())
}

/// The document as Primateria reads XML (`{root: content}`, see `formats/xml`).
fn xml_json(doc: &roxmltree::Document) -> Json {
    let root = doc.root_element();
    Json::Object(
        [(root.tag_name().name().to_string(), xml_content(root))]
            .into_iter()
            .collect(),
    )
}

fn xml_content(e: roxmltree::Node) -> Json {
    let texts = e
        .children()
        .filter(|c| c.is_text())
        .filter_map(|c| c.text());
    let has_children = e.children().any(|c| c.is_element());
    if !has_children && e.attributes().len() == 0 {
        return Json::String(texts.collect());
    }
    let mut map = serde_json::Map::new();
    for a in e.attributes() {
        map.insert(format!("@{}", a.name()), a.value().into());
    }
    for child in e.children().filter(|c| c.is_element()) {
        let v = xml_content(child);
        match map.get_mut(child.tag_name().name()) {
            None => {
                map.insert(child.tag_name().name().to_string(), v);
            }
            // Content is never an array, so an array here holds repeated names.
            Some(Json::Array(items)) => items.push(v),
            Some(first) => *first = Json::Array(vec![first.take(), v]),
        }
    }
    let ws: &[char] = &[' ', '\t', '\n', '\r'];
    let text: String = texts.filter(|t| !t.trim_matches(ws).is_empty()).collect();
    let text = if has_children {
        text.trim_matches(ws)
    } else {
        &text
    };
    if !text.is_empty() {
        map.insert("#text".into(), text.into());
    }
    Json::Object(map)
}

/// Writes the roxmltree document back, indented by 2 like Primateria.
fn xml_write(doc: &roxmltree::Document) -> Vec<u8> {
    let mut writer = Writer::new_with_indent(Vec::new(), b' ', 2);
    writer
        .write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))
        .unwrap();
    xml_write_node(&mut writer, doc.root_element()).unwrap();
    let mut out = writer.into_inner();
    out.push(b'\n');
    out
}

fn xml_write_node(w: &mut Writer<Vec<u8>>, n: roxmltree::Node) -> std::io::Result<()> {
    if n.is_text() {
        return w.write_event(Event::Text(BytesText::new(n.text().unwrap_or(""))));
    }
    if !n.is_element() {
        return Ok(()); // comments and processing instructions: none in the inputs
    }
    let start = BytesStart::new(n.tag_name().name())
        .with_attributes(n.attributes().map(|a| (a.name(), a.value())));
    if !n.has_children() {
        return w.write_event(Event::Empty(start));
    }
    w.write_event(Event::Start(start.borrow()))?;
    for child in n.children() {
        xml_write_node(w, child)?;
    }
    w.write_event(Event::End(start.to_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn primateria_json(id: FormatId, text: &str) -> Json {
        let obj = primateria::registry()
            .decode_from(text.as_bytes(), id, &Limits::default())
            .unwrap();
        let Object::Data(v) = obj else {
            panic!("not data")
        };
        to_json(&v)
    }

    #[test]
    fn primateria_values_convert_like_serde_json_reads_them() {
        let text = r#"{"a": [1, -2, 2.5, true, null, "s"], "m": {"k": "v"}}"#;
        let want: Json = serde_json::from_str(text).unwrap();
        assert_eq!(primateria_json(FormatId::Json, text), want);
    }

    #[test]
    fn xml_json_follows_the_primateria_convention() {
        let text = r#"<r a="1"><b>x</b><b>y</b><c/><d k="v">t</d> tail </r>"#;
        let doc = roxmltree::Document::parse(text).unwrap();
        assert_eq!(xml_json(&doc), primateria_json(FormatId::Xml, text));
        assert_eq!(xml_json(&doc)["r"]["b"], serde_json::json!(["x", "y"]));
    }
}
