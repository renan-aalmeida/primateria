//! Whole files, both ways. The examples follow those of RFC 6350, 2426 and
//! 5545, cut to what each test needs.

use primateria_core::{
    Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Limits, Object, Probe,
    Result, Value,
};
use primateria_format_vobject::{
    IcsDecoder, IcsEncoder, IcsProbe, VcfDecoder, VcfEncoder, VcfProbe,
};

fn decode(decoder: &dyn Decoder, text: &str) -> Result<Value<'static>> {
    let limits = Limits::default();
    let object = decoder.decode(text.as_bytes(), &DecodeContext::new(&limits))?;
    Ok(object.as_data().expect("data").clone().into_owned())
}

fn encode(encoder: &dyn Encoder, value: Value<'static>) -> Result<String> {
    let bytes = encoder.encode(&Object::Data(value), &EncodeOptions::default())?;
    Ok(String::from_utf8(bytes).unwrap())
}

fn row(entries: &[(&'static str, &'static str)]) -> Value<'static> {
    let entries = entries.iter();
    Value::Map(
        entries
            .map(|&(k, v)| (k.into(), Value::String(v.into())))
            .collect(),
    )
}

const CARDS: &str =
    "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Lima;Ana;Maria;Dra.;\r\nFN:Dra. Ana Maria Lima\r\n\
ORG:ABC\\, Inc.;Vendas\r\nTEL;TYPE=CELL:+55 11 91234-5678\r\nTEL;TYPE=CELL:+55 11 3333-4444\r\n\
item1.EMAIL;type=INTERNET:ana@example.com\r\nitem1.X-ABLabel:Trabalho\r\n\
NOTE:Primeira linha\\nsegunda\\, com v\r\n \u{ed}rgula\r\nEND:VCARD\r\n\
begin:vcard\r\nversion:3.0\r\nn:Souza;Bia;;;\r\nfn:Bia Souza\r\nend:vcard\r\n";

#[test]
fn contacts() {
    assert_eq!(VcfProbe.probe(CARDS.as_bytes()), Confidence::Certain);
    let value = decode(&VcfDecoder, CARDS).unwrap();
    let ana = [
        ("VERSION", "3.0"),
        ("N", "Lima;Ana;Maria;Dra.;"),
        ("FN", "Dra. Ana Maria Lima"),
        ("ORG", "ABC\\, Inc.;Vendas"),
        ("TEL;TYPE=CELL", "+55 11 91234-5678"),
        ("TEL;TYPE=CELL#2", "+55 11 3333-4444"),
        ("item1.EMAIL;TYPE=INTERNET", "ana@example.com"),
        ("item1.X-ABLABEL", "Trabalho"),
        ("NOTE", "Primeira linha\nsegunda, com v\u{ed}rgula"),
    ];
    let bia = ana.map(|(key, _)| match key {
        "VERSION" => (key, "3.0"),
        "N" => (key, "Souza;Bia;;;"),
        "FN" => (key, "Bia Souza"),
        _ => (key, ""),
    });
    assert_eq!(value, Value::Array(vec![row(&ana), row(&bia)]));
    let written = encode(&VcfEncoder, value.clone()).unwrap();
    assert!(
        written.contains("\r\nTEL;TYPE=CELL:+55 11 3333-4444\r\n"),
        "{written}"
    );
    assert_eq!(decode(&VcfDecoder, &written).unwrap(), value);
}

#[test]
fn version_2_1_is_read_as_3_0() {
    let old =
        "BEGIN:VCARD\r\nVERSION:2.1\r\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Jos=C3=A9;;;;\r\n\
        FN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Jos=C3=A9=\r\n Jr\r\nTEL;CELL;PREF:1\r\n\
        PHOTO;JPEG;ENCODING=BASE64:/9j/\r\n 4AAQ\r\n\r\nEND:VCARD\r\n";
    assert_eq!(
        decode(&VcfDecoder, old).unwrap(),
        Value::Array(vec![row(&[
            ("VERSION", "3.0"),
            ("N", "José;;;;"),
            ("FN", "José Jr"),
            ("TEL;TYPE=CELL;TYPE=PREF", "1"),
            ("PHOTO;ENCODING=b;TYPE=JPEG", "/9j/4AAQ"),
        ])])
    );
}

#[test]
fn a_spreadsheet_becomes_contacts() {
    let sheet = Value::Array(vec![Value::Map(vec![
        ("fn".into(), Value::String("Ana; Lima".into())),
        ("Tel;type=cell".into(), Value::Int(5511912345678)),
        ("email".into(), Value::Null),
    ])]);
    assert_eq!(
        encode(&VcfEncoder, sheet).unwrap(),
        "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Ana\\; Lima;;;;\r\nFN:Ana\\; Lima\r\n\
         TEL;TYPE=cell:5511912345678\r\nEND:VCARD\r\n"
    );
    for bad in [
        row(&[("name", "Ana")]),
        row(&[("FN", "Ana"), ("full name", "x")]),
        row(&[("FN", "Ana"), ("TEL", "1\n2")]),
        row(&[("FN", "Ana"), ("END", "VCARD")]),
        Value::Int(1),
    ] {
        let error = encode(&VcfEncoder, Value::Array(vec![bad.clone()])).unwrap_err();
        assert!(matches!(error, Error::WouldLoseData(_)), "{bad:?}: {error}");
    }
}

const CALENDAR: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//x//EN\r\nBEGIN:VTIMEZONE\r\n\
TZID:America/New_York\r\nBEGIN:STANDARD\r\nDTSTART:19981025T020000\r\nTZOFFSETFROM:-0400\r\n\
TZOFFSETTO:-0500\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:1@example.com\r\n\
DTSTAMP:19970901T130000Z\r\nDTSTART;TZID=America/New_York:19970902T090000\r\n\
RRULE:FREQ=WEEKLY;COUNT=10\r\nSUMMARY:Reuni\u{e3}o\\, sala 2\r\nBEGIN:VALARM\r\nTRIGGER:-PT30M\r\n\
ACTION:DISPLAY\r\nDESCRIPTION:a\\nb\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\n\
UID:2@example.com\r\nDTSTAMP:19970901T130000Z\r\nDTSTART;VALUE=DATE:19971102\r\nEND:VEVENT\r\n\
END:VCALENDAR\r\n";

#[test]
fn events() {
    assert_eq!(IcsProbe.probe(CALENDAR.as_bytes()), Confidence::Certain);
    let value = decode(&IcsDecoder, CALENDAR).unwrap();
    let first = [
        ("UID", "1@example.com"),
        ("DTSTAMP", "1997-09-01T13:00:00Z"),
        ("DTSTART;TZID=America/New_York", "1997-09-02T09:00:00"),
        ("RRULE", "FREQ=WEEKLY;COUNT=10"),
        ("SUMMARY", "Reuni\u{e3}o, sala 2"),
        (
            "VALARM",
            "TRIGGER:-PT30M\nACTION:DISPLAY\nDESCRIPTION:a\\nb",
        ),
        ("DTSTART", ""),
    ];
    let second = first.map(|(key, _)| match key {
        "UID" => (key, "2@example.com"),
        "DTSTAMP" => (key, "1997-09-01T13:00:00Z"),
        "DTSTART" => (key, "1997-11-02"),
        _ => (key, ""),
    });
    assert_eq!(value, Value::Array(vec![row(&first), row(&second)]));
    let written = encode(&IcsEncoder, value.clone()).unwrap();
    assert!(
        written.contains("DTSTART;VALUE=DATE:19971102\r\n"),
        "{written}"
    );
    assert!(
        written.contains("BEGIN:VALARM\r\nTRIGGER:-PT30M\r\n"),
        "{written}"
    );
    assert_eq!(decode(&IcsDecoder, &written).unwrap(), value);
}

#[test]
fn tasks_have_a_type() {
    let text = "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:1\nDTSTAMP:20260101T000000Z\nSUMMARY:x\nEND:VTODO\n\
        BEGIN:VEVENT\nUID:2\nDTSTAMP:20260101T000000Z\nDTSTART:20260101T000000\nEND:VEVENT\nEND:VCALENDAR\n";
    let value = decode(&IcsDecoder, text).unwrap();
    let Value::Array(rows) = &value else { panic!() };
    assert!(
        matches!(&rows[0], Value::Map(row) if row[0] == ("type".into(), Value::String("VTODO".into())))
    );
    let written = encode(&IcsEncoder, value.clone()).unwrap();
    assert_eq!(decode(&IcsDecoder, &written).unwrap(), value);
}

#[test]
fn a_spreadsheet_becomes_events() {
    let sheet = |start| Value::Array(vec![row(&[("summary", "Festa"), ("dtstart", start)])]);
    let one = encode(&IcsEncoder, sheet("2026-12-31 22:00")).unwrap();
    assert!(
        one.contains(
            "\r\nDTSTAMP:19700101T000000Z\r\nSUMMARY:Festa\r\nDTSTART:20261231T220000\r\n"
        ),
        "{one}"
    );
    // The same entry has the same UID, another one another.
    let uid = |text: &str| {
        text.lines()
            .find(|l| l.starts_with("UID:"))
            .unwrap()
            .to_owned()
    };
    assert_eq!(
        uid(&one),
        uid(&encode(&IcsEncoder, sheet("2026-12-31T22:00:00")).unwrap())
    );
    assert_ne!(
        uid(&one),
        uid(&encode(&IcsEncoder, sheet("2027-12-31T22:00:00")).unwrap())
    );
    for bad in [
        sheet("31/12/2026"),
        sheet(""),
        Value::Array(vec![row(&[("DTSTART", "2026-12-31"), ("VALARM", "x")])]),
    ] {
        assert!(matches!(
            encode(&IcsEncoder, bad),
            Err(Error::WouldLoseData(_))
        ));
    }
}

#[test]
fn names_repeated_per_entry_are_bounded() {
    // One 1000-byte name over 1200 entries would copy 1.2 MB of names from a
    // file of 36 KB: they may total max_input_bytes.
    let limits = Limits {
        max_input_bytes: 1 << 20,
        ..Limits::default()
    };
    let name = format!("X-{}", "K".repeat(998));
    let ics = format!(
        "BEGIN:VCALENDAR\nBEGIN:VEVENT\n{name}:v\nEND:VEVENT\n{}END:VCALENDAR\n",
        "BEGIN:VEVENT\nEND:VEVENT\n".repeat(1199)
    );
    let vcf = format!(
        "BEGIN:VCARD\n{name}:v\nEND:VCARD\n{}",
        "BEGIN:VCARD\nEND:VCARD\n".repeat(1199)
    );
    for (decoder, text) in [(&IcsDecoder as &dyn Decoder, &ics), (&VcfDecoder, &vcf)] {
        assert!(matches!(
            decoder.decode(text.as_bytes(), &DecodeContext::new(&limits)),
            Err(Error::LimitExceeded("vobject: repeated names"))
        ));
        assert!(decode(decoder, text).is_ok());
    }
}

#[test]
fn malformed() {
    for text in [
        "",
        "BEGIN:VCARD\r\n",
        "FN:x",
        "BEGIN:VCARD\r\nFN\r\nEND:VCARD",
        "END:VCARD",
    ] {
        let error = decode(&VcfDecoder, text).unwrap_err();
        assert!(matches!(error, Error::Corrupt(_)), "{text}: {error}");
    }
    for text in [
        "",
        "BEGIN:VCALENDAR",
        "BEGIN:VEVENT\nEND:VEVENT",
        "X:1",
        "BEGIN:VCALENDAR\nBEGIN:VEVENT\nEND:VCALENDAR\nEND:VEVENT",
    ] {
        let error = decode(&IcsDecoder, text).unwrap_err();
        assert!(matches!(error, Error::Corrupt(_)), "{text}: {error}");
    }
    let empty = decode(&IcsDecoder, "BEGIN:VCALENDAR\nEND:VCALENDAR").unwrap();
    assert_eq!(empty, Value::Array(vec![]));
}
