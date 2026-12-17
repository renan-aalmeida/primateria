//! Handwritten cases: malformed input, DOCTYPE and encodings, limits, the
//! encoder's exact output and its `WouldLoseData` cases.

use primateria_core::{
    Class, Confidence, DecodeContext, Decoder, EncodeOptions, Encoder, Error, Image, ImageBuffer,
    Limits, Object, Probe, Result,
};

/// Test values own their strings.
type Value = primateria_core::Value<'static>;
use primateria_format_xml::{XmlDecoder, XmlEncoder, XmlProbe};

fn decode_with(input: &[u8], limits: &Limits) -> Result<Value> {
    let object = XmlDecoder.decode(input, &DecodeContext::new(limits))?;
    assert_eq!(object.class(), Class::Data);
    Ok(object.as_data().expect("data object").clone().into_owned())
}

fn decode(input: &[u8]) -> Result<Value> {
    decode_with(input, &Limits::default())
}

fn encode(value: &Value) -> Result<Vec<u8>> {
    XmlEncoder.encode(&Object::Data(value.clone()), &EncodeOptions::default())
}

fn s(text: &str) -> Value {
    Value::String(text.to_owned().into())
}

fn map(entries: Vec<(&str, Value)>) -> Value {
    Value::Map(
        entries
            .into_iter()
            .map(|(k, v)| (k.to_owned().into(), v))
            .collect(),
    )
}

#[test]
fn decodes_small_documents() {
    let cases: Vec<(&[u8], Value)> = vec![
        (b"<a/>", map(vec![("a", s(""))])),
        (b"<a></a  >", map(vec![("a", s(""))])),
        (b"\xEF\xBB\xBF<a> x </a>\n", map(vec![("a", s(" x "))])),
        (
            b"<?xml version=\"1.0\" encoding=\"Utf-8\" standalone='yes' ?><a/>",
            map(vec![("a", s(""))]),
        ),
        (
            b"<a x = 'v' \n y=\"w\" />",
            map(vec![("a", map(vec![("@x", s("v")), ("@y", s("w"))]))]),
        ),
        (
            b"<p:a xmlns:p=\"urn:p\" p:x=\"1\"><p:b/></p:a>",
            map(vec![(
                "p:a",
                map(vec![
                    ("@xmlns:p", s("urn:p")),
                    ("@p:x", s("1")),
                    ("p:b", s("")),
                ]),
            )]),
        ),
        (
            b"<a> x <b/> <c/> y <b>2</b> z </a>",
            map(vec![(
                "a",
                map(vec![
                    ("b", Value::Array(vec![s(""), s("2")])),
                    ("c", s("")),
                    ("#text", s("x  y  z")),
                ]),
            )]),
        ),
    ];
    for (input, expected) in cases {
        let text = String::from_utf8_lossy(input);
        assert_eq!(decode(input).unwrap(), expected, "{text}");
    }
}

#[test]
fn malformed_input_is_corrupt() {
    let cases: &[(&[u8], &str)] = &[
        (b"<a></b>", "xml: mismatched end tag"),
        (b"<a><b></a></b>", "xml: mismatched end tag"),
        (b"<a/><b/>", "xml: more than one root element"),
        (b"<a></a></a>", "xml: more than one root element"),
        (b"<a x=\"1\" x='2'/>", "xml: duplicate attribute"),
        (b"<a>&nbsp;</a>", "xml: undefined entity"),
        (b"<a x=\"&foo;\"/>", "xml: undefined entity"),
        (b"<a x=\"<\"/>", "xml: '<' in attribute value"),
        (b"<a>&#0;</a>", "xml: bad character reference"),
        (b"<a>&#x0;</a>", "xml: bad character reference"),
        (b"<a>&#1;</a>", "xml: bad character reference"),
        (b"<a>&#xD800;</a>", "xml: bad character reference"),
        (b"<a>&#xFFFE;</a>", "xml: bad character reference"),
        (b"<a>&#x110000;</a>", "xml: bad character reference"),
        (
            b"<a>&#99999999999999999999;</a>",
            "xml: bad character reference",
        ),
        (b"<a>&#;</a>", "xml: bad character reference"),
        (b"<a>&#x;</a>", "xml: bad character reference"),
        (b"<a>&#X41;</a>", "xml: bad character reference"),
        (b"<a>&#65</a>", "xml: bad character reference"),
        (b"<a>&amp</a>", "xml: bad entity reference"),
        (b"<a>& b</a>", "xml: bad entity reference"),
        (b"<a/>text", "xml: content outside the root element"),
        (b"<a/>&amp;", "xml: content outside the root element"),
        (b"text<a/>", "xml: content outside the root element"),
        (b"", "xml: no root element"),
        (b"  <!-- only a comment -->\n", "xml: no root element"),
        (b"<a>", "xml: unclosed element"),
        (b"<a><b>text</b>", "xml: unclosed element"),
        (b"<a>]]></a>", "xml: ']]>' in text"),
        (b"<!-- a -- b --><a/>", "xml: '--' in comment"),
        (b"<a><!-- a --->", "xml: '--' in comment"),
        (b"<!-- open<a/>", "xml: unterminated comment"),
        (b"<a><![CDATA[x</a>", "xml: unterminated CDATA section"),
        (
            b"<a><?pi data</a>",
            "xml: unterminated processing instruction",
        ),
        (b"<a><?pi</a>", "xml: bad processing instruction"),
        (b"<a><?pi?x?></a>", "xml: bad processing instruction"),
        (
            b" <?xml version=\"1.0\"?><a/>",
            "xml: misplaced XML declaration",
        ),
        (b"<a><?XML x?></a>", "xml: misplaced XML declaration"),
        (b"<?xml?><a/>", "xml: bad XML declaration"),
        (b"<?xml version=\"2.0\"?><a/>", "xml: bad XML declaration"),
        (
            b"<?xml version=\"1.0\" encoding=\"?\"?><a/>",
            "xml: bad XML declaration",
        ),
        (
            b"<?xml version=\"1.0\" standalone=\"maybe\"?><a/>",
            "xml: bad XML declaration",
        ),
        (
            b"<?xml version=\"1.0\"encoding=\"UTF-8\"?><a/>",
            "xml: bad XML declaration",
        ),
        (
            b"<?xml encoding=\"UTF-8\" version=\"1.0\"?><a/>",
            "xml: bad XML declaration",
        ),
        (b"<?xml version=\"1.0\"><a/>", "xml: bad XML declaration"),
        (b"<1a/>", "xml: invalid name"),
        (b"<a></ a>", "xml: invalid name"),
        (b"<a -x=\"1\"/>", "xml: invalid name"),
        (b"<a x=\"1\"y=\"2\"/>", "xml: malformed start tag"),
        (b"<a x/>", "xml: malformed start tag"),
        (b"<a", "xml: malformed start tag"),
        (b"<a></a", "xml: malformed end tag"),
        (b"<a x=1/>", "xml: unquoted attribute value"),
        (b"<a x='1\"/>", "xml: unterminated attribute value"),
        (b"<a><!ELEMENT x></a>", "xml: invalid markup"),
        (b"<a>\0</a>", "xml: invalid character"),
        (b"<a>\x01</a>", "xml: invalid character"),
        (b"<!-- \x0B --><a/>", "xml: invalid character"),
        ("<a>\u{FFFF}</a>".as_bytes(), "xml: invalid character"),
        (b"<a>\xFF</a>", "xml: invalid UTF-8"),
        (b"<a>\xC3</a>", "xml: invalid UTF-8"),
        (b"\xEF\xBB<a/>", "xml: invalid UTF-8"),
    ];
    for &(input, message) in cases {
        let text = String::from_utf8_lossy(input);
        match decode(input) {
            Err(Error::Corrupt(got)) => assert_eq!(got, message, "{text}"),
            other => panic!("{text}: {other:?}"),
        }
    }
}

#[test]
fn doctype_is_unsupported() {
    let xxe = "<?xml version=\"1.0\"?>\n\
        <!DOCTYPE foo [ <!ENTITY xxe SYSTEM \"file:///etc/passwd\"> ]>\n\
        <foo>&xxe;</foo>";
    let mut laughs =
        String::from("<?xml version=\"1.0\"?>\n<!DOCTYPE lolz [\n<!ENTITY lol \"lol\">\n");
    for level in 1..10 {
        let previous = if level == 1 {
            "lol".to_owned()
        } else {
            format!("lol{}", level - 1)
        };
        laughs += &format!(
            "<!ENTITY lol{level} \"{}\">\n",
            format!("&{previous};").repeat(10)
        );
    }
    laughs += "]>\n<lolz>&lol9;</lolz>";
    for input in [
        "<!DOCTYPE a><a/>",
        "<!-- first --><!DOCTYPE a SYSTEM \"a.dtd\"><a/>",
        xxe,
        &laughs,
        "<a><!DOCTYPE a></a>",
        "<a/><!DOCTYPE a>",
    ] {
        match decode(input.as_bytes()) {
            Err(Error::UnsupportedFeature("xml: DOCTYPE")) => {}
            other => panic!("{input}: {other:?}"),
        }
    }
}

#[test]
fn other_encodings_and_versions_are_unsupported() {
    let cases: &[(&[u8], &str)] = &[
        (
            b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a>caf\xE9</a>",
            "xml: non-UTF-8 encoding",
        ),
        (
            b"<?xml version='1.0' encoding='UTF-16'?><a/>",
            "xml: non-UTF-8 encoding",
        ),
        (
            b"<?xml version=\"1.1\"?><a/>",
            "xml: version other than 1.0",
        ),
    ];
    for &(input, message) in cases {
        let text = String::from_utf8_lossy(input);
        match decode(input) {
            Err(Error::UnsupportedFeature(got)) => assert_eq!(got, message, "{text}"),
            other => panic!("{text}: {other:?}"),
        }
    }
}

#[test]
fn depth_limit_counts_element_nesting() {
    let nested = |depth: usize| format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth));
    assert!(decode(nested(128).as_bytes()).is_ok());
    assert!(matches!(
        decode(nested(129).as_bytes()),
        Err(Error::LimitExceeded("data depth"))
    ));
    // Far past the limit, and unclosed: an error, not a stack overflow.
    assert!(matches!(
        decode("<a>".repeat(1 << 20).as_bytes()),
        Err(Error::LimitExceeded("data depth"))
    ));
    let limits = Limits {
        max_data_depth: 2,
        ..Limits::default()
    };
    assert!(decode_with(b"<a><b/></a>", &limits).is_ok());
    assert!(matches!(
        decode_with(b"<a><b><c/></b></a>", &limits),
        Err(Error::LimitExceeded("data depth"))
    ));
}

#[test]
fn node_limit_counts_every_value() {
    // The document map, `a`, `@x`, two `b`, the `b` array and `#text`.
    let input = b"<a x=\"1\"><b/><b/>t</a>";
    let with = |nodes| Limits {
        max_data_nodes: nodes,
        ..Limits::default()
    };
    assert!(decode_with(input, &with(7)).is_ok());
    assert!(matches!(
        decode_with(input, &with(6)),
        Err(Error::LimitExceeded("data nodes"))
    ));
    let many = format!("<a>{}</a>", "<b/>".repeat(1000));
    assert!(matches!(
        decode_with(many.as_bytes(), &with(500)),
        Err(Error::LimitExceeded("data nodes"))
    ));
}

#[test]
fn input_limit_is_checked() {
    let limits = Limits {
        max_input_bytes: 3,
        ..Limits::default()
    };
    assert!(decode_with(b"<a/>", &limits)
        .is_err_and(|err| matches!(err, Error::LimitExceeded("input bytes"))));
}

#[test]
fn encodes_the_convention_exactly() {
    let value = map(vec![(
        "doc",
        map(vec![
            ("@id", Value::Int(7)),
            ("title", s("A & B <c> ]]>")),
            (
                "item",
                Value::Array(vec![
                    s("one"),
                    map(vec![("@n", Value::Float(2.5)), ("#text", s("two"))]),
                    Value::Bool(true),
                ]),
            ),
            ("empty", s("")),
            (
                "nested",
                map(vec![
                    ("@q", s("say \"hi\"\t&\n<x>\r")),
                    (
                        "leaf",
                        Value::DateTime("2026-12-15T00:00:00Z".to_owned().into()),
                    ),
                ]),
            ),
            ("#text", s("tail\ntext")),
            ("@late", Value::Bool(false)),
            ("big", Value::Float(1e16)),
            ("attrs-only", map(vec![("@a", s("1"))])),
            ("cr", s("a\r\nb")),
            ("p:x", Value::Int(-3)),
        ]),
    )]);
    let expected = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <doc id=\"7\" late=\"false\">\n  \
        <title>A &amp; B &lt;c&gt; ]]&gt;</title>\n  \
        <item>one</item>\n  \
        <item n=\"2.5\">two</item>\n  \
        <item>true</item>\n  \
        <empty></empty>\n  \
        <nested q=\"say &quot;hi&quot;&#9;&amp;&#10;&lt;x>&#13;\">\n    \
        <leaf>2026-12-15T00:00:00Z</leaf>\n  \
        </nested>\n  \
        tail\ntext\n  \
        <big>1e+16</big>\n  \
        <attrs-only a=\"1\"></attrs-only>\n  \
        <cr>a&#13;\nb</cr>\n  \
        <p:x>-3</p:x>\n\
        </doc>\n";
    let encoded = encode(&value).unwrap();
    assert_eq!(String::from_utf8(encoded.clone()).unwrap(), expected);

    // Every scalar reads back as a string; attributes come first and `#text` last.
    let back = map(vec![(
        "doc",
        map(vec![
            ("@id", s("7")),
            ("@late", s("false")),
            ("title", s("A & B <c> ]]>")),
            (
                "item",
                Value::Array(vec![
                    s("one"),
                    map(vec![("@n", s("2.5")), ("#text", s("two"))]),
                    s("true"),
                ]),
            ),
            ("empty", s("")),
            (
                "nested",
                map(vec![
                    ("@q", s("say \"hi\"\t&\n<x>\r")),
                    ("leaf", s("2026-12-15T00:00:00Z")),
                ]),
            ),
            ("big", s("1e+16")),
            ("attrs-only", map(vec![("@a", s("1"))])),
            ("cr", s("a\r\nb")),
            ("p:x", s("-3")),
            ("#text", s("tail\ntext")),
        ]),
    )]);
    assert_eq!(decode(&encoded).unwrap(), back);
}

#[test]
fn encoder_refuses_what_xml_cannot_hold() {
    let top = "xml: the top level must be a map with one key, the root element";
    let name = "xml: invalid element or attribute name";
    let scalars = "xml: attributes and #text must be scalars";
    let cases: Vec<(Value, &str)> = vec![
        (s("x"), top),
        (Value::Array(vec![]), top),
        (map(vec![]), top),
        (map(vec![("a", s("")), ("b", s(""))]), top),
        (
            map(vec![("a", Value::Array(vec![s("x")]))]),
            "xml: the root element cannot be an array",
        ),
        (
            map(vec![(
                "a",
                map(vec![("b", Value::Array(vec![Value::Array(vec![s("x")])]))]),
            )]),
            "xml: nested arrays",
        ),
        (
            map(vec![("a", map(vec![("b", Value::Array(vec![]))]))]),
            "xml: empty array",
        ),
        (map(vec![("a", Value::Null)]), "xml: null"),
        (
            map(vec![("a", map(vec![("@x", Value::Null)]))]),
            "xml: null",
        ),
        (
            map(vec![(
                "a",
                map(vec![("b", Value::Array(vec![Value::Null]))]),
            )]),
            "xml: null",
        ),
        (
            map(vec![("a", map(vec![("#text", Value::Null)]))]),
            "xml: null",
        ),
        (map(vec![("a", map(vec![("@x", map(vec![]))]))]), scalars),
        (
            map(vec![("a", map(vec![("@x", Value::Array(vec![]))]))]),
            scalars,
        ),
        (
            map(vec![("a", map(vec![("b", s("")), ("#text", map(vec![]))]))]),
            scalars,
        ),
        (
            map(vec![("a", map(vec![("b", s("")), ("b", s(""))]))]),
            "xml: duplicate key",
        ),
        (
            map(vec![("a", map(vec![("@x", s("")), ("@x", s(""))]))]),
            "xml: duplicate key",
        ),
        (map(vec![("", s(""))]), name),
        (map(vec![("1a", s(""))]), name),
        (map(vec![("a b", s(""))]), name),
        (map(vec![("#text", s(""))]), name),
        (map(vec![("@a", s(""))]), name),
        (map(vec![("a", map(vec![("@", s(""))]))]), name),
        (map(vec![("a", map(vec![("@@x", s(""))]))]), name),
        (map(vec![("a", map(vec![("#comment", s(""))]))]), name),
        (map(vec![("a", s("\u{1}"))]), "xml: control character"),
        (map(vec![("a", s("\0"))]), "xml: control character"),
        (
            map(vec![("a", map(vec![("@x", s("\u{1F}"))]))]),
            "xml: control character",
        ),
        (
            map(vec![("a", s("\u{FFFF}"))]),
            "xml: noncharacter U+FFFE or U+FFFF",
        ),
        (
            map(vec![("a", map(vec![("@x", s("\u{FFFE}"))]))]),
            "xml: noncharacter U+FFFE or U+FFFF",
        ),
    ];
    for (value, message) in cases {
        match encode(&value) {
            Err(Error::WouldLoseData(got)) => assert_eq!(got, message, "{value:?}"),
            other => panic!("{value:?}: {other:?}"),
        }
    }
}

#[test]
fn encoder_depth_follows_the_default_limit() {
    let nested = |depth: usize| {
        let mut value = s("leaf");
        for _ in 0..depth {
            value = map(vec![("a", value)]);
        }
        value
    };
    assert!(encode(&nested(128)).is_ok());
    assert!(matches!(
        encode(&nested(129)),
        Err(Error::LimitExceeded("data depth"))
    ));
}

#[test]
fn non_data_is_class_mismatch() {
    let image = Object::Image(Image::new(ImageBuffer::rgba8(1, 1, vec![0; 4]).unwrap()));
    assert!(matches!(
        XmlEncoder.encode(&image, &EncodeOptions::default()),
        Err(Error::ClassMismatch {
            from: Class::Image,
            to: Class::Data
        })
    ));
}

#[test]
fn utf16_with_a_bom_reads_like_utf8() {
    let utf8 = "<?xml version=\"1.0\"?>\r\n<nome lang=\"pt\">João 😀</nome>";
    let expected = decode(utf8.as_bytes()).unwrap();
    for (bom, unit, declared) in [
        (
            [0xFF, 0xFE],
            u16::to_le_bytes as fn(u16) -> [u8; 2],
            "UTF-16",
        ),
        ([0xFE, 0xFF], u16::to_be_bytes, "utf-16"),
    ] {
        let text = utf8.replace("?>", &format!(" encoding=\"{declared}\"?>"));
        let input: Vec<u8> = bom
            .into_iter()
            .chain(text.encode_utf16().flat_map(unit))
            .collect();
        assert_eq!(decode(&input).unwrap(), expected);
        assert_eq!(XmlProbe.probe(&input), Confidence::Certain);
        // Without a declaration too; UTF-8 declared in UTF-16 is not believed.
        let bare: Vec<u8> = bom
            .into_iter()
            .chain("<a/>".encode_utf16().flat_map(unit))
            .collect();
        assert!(decode(&bare).is_ok());
        let wrong: Vec<u8> = bom
            .into_iter()
            .chain(
                "<?xml version='1.0' encoding='UTF-8'?><a/>"
                    .encode_utf16()
                    .flat_map(unit),
            )
            .collect();
        assert!(matches!(
            decode(&wrong),
            Err(Error::UnsupportedFeature("xml: non-UTF-8 encoding"))
        ));
    }
    assert!(matches!(
        decode(b"\xFF\xFE<\0a"),
        Err(Error::Corrupt("xml: invalid UTF-16"))
    ));
}
