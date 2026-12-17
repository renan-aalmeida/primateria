//! Test-only helpers: a tiny JSON reader for the oracle files, and value
//! comparison. Format crates never depend on each other, so this is not the
//! json crate; it reads only what `fixtures.py` writes and panics on
//! anything else.

/// Test values own their strings.
type Value = primateria_core::Value<'static>;

/// JSON text as a `Value`. An integer literal (no `.`, `e` or `E`) is an
/// `Int`, any other number a `Float`; `{"$float": "inf" | "-inf" | "nan"}`
/// is that float.
pub fn parse_json(text: &str) -> Value {
    let mut reader = Reader {
        bytes: text.as_bytes(),
        at: 0,
    };
    let value = reader.value();
    reader.ws();
    assert_eq!(reader.at, reader.bytes.len(), "trailing JSON text");
    value
}

/// Equality where an oracle `String(s)` stands for our `DateTime(s)` (JSON
/// has no datetimes), and floats compare by bits with every NaN equal.
pub fn same_value(ours: &Value, expected: &Value) -> bool {
    match (ours, expected) {
        (Value::DateTime(a), Value::String(b)) => a == b,
        (Value::Float(a), Value::Float(b)) => {
            a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b))
        }
        (Value::Map(a), Value::Map(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((ka, a), (kb, b))| ka == kb && same_value(a, b))
        }
        _ => ours == expected,
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn value(&mut self) -> Value {
        self.ws();
        match self.bytes[self.at] {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' => Value::String(self.string().into()),
            b't' => self.word("true", Value::Bool(true)),
            b'f' => self.word("false", Value::Bool(false)),
            b'n' => self.word("null", Value::Null),
            _ => self.number(),
        }
    }

    fn object(&mut self) -> Value {
        self.at += 1;
        let mut entries = Vec::new();
        self.ws();
        if self.bytes[self.at] == b'}' {
            self.at += 1;
            return Value::Map(entries);
        }
        loop {
            self.ws();
            let key = self.string();
            self.ws();
            self.expect(b':');
            entries.push((key.into(), self.value()));
            self.ws();
            self.at += 1;
            match self.bytes[self.at - 1] {
                b',' => {}
                b'}' => break,
                other => panic!("unexpected {:?} in an object", char::from(other)),
            }
        }
        match entries.as_slice() {
            [(key, Value::String(name))] if key == "$float" => Value::Float(match &**name {
                "inf" => f64::INFINITY,
                "-inf" => f64::NEG_INFINITY,
                "nan" => f64::NAN,
                other => panic!("unknown $float {other}"),
            }),
            _ => Value::Map(entries),
        }
    }

    fn array(&mut self) -> Value {
        self.at += 1;
        let mut items = Vec::new();
        self.ws();
        if self.bytes[self.at] == b']' {
            self.at += 1;
            return Value::Array(items);
        }
        loop {
            items.push(self.value());
            self.ws();
            self.at += 1;
            match self.bytes[self.at - 1] {
                b',' => {}
                b']' => return Value::Array(items),
                other => panic!("unexpected {:?} in an array", char::from(other)),
            }
        }
    }

    fn string(&mut self) -> String {
        self.expect(b'"');
        let mut out = Vec::new();
        loop {
            let b = self.bytes[self.at];
            self.at += 1;
            match b {
                b'"' => return String::from_utf8(out).expect("UTF-8 string"),
                b'\\' => {
                    let escape = self.bytes[self.at];
                    self.at += 1;
                    let c = match escape {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.unicode(),
                        other => panic!("bad escape {:?}", char::from(other)),
                    };
                    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                _ => out.push(b),
            }
        }
    }

    /// After `\u`: four hex digits, or a surrogate pair `\uD8xx\uDCxx`.
    fn unicode(&mut self) -> char {
        let high = self.hex4();
        if (0xD800..0xDC00).contains(&high) {
            self.expect(b'\\');
            self.expect(b'u');
            let low = self.hex4();
            char::from_u32(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)).expect("pair")
        } else {
            char::from_u32(high).expect("scalar value")
        }
    }

    fn hex4(&mut self) -> u32 {
        let hex = std::str::from_utf8(&self.bytes[self.at..self.at + 4]).expect("hex");
        self.at += 4;
        u32::from_str_radix(hex, 16).expect("hex digits")
    }

    fn number(&mut self) -> Value {
        let start = self.at;
        while self
            .bytes
            .get(self.at)
            .is_some_and(|b| b.is_ascii_digit() || b"+-.eE".contains(b))
        {
            self.at += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.at]).expect("ASCII number");
        if text.contains(['.', 'e', 'E']) {
            Value::Float(text.parse().expect("float"))
        } else {
            Value::Int(text.parse().expect("i64"))
        }
    }

    fn word(&mut self, word: &str, value: Value) -> Value {
        assert!(
            self.bytes[self.at..].starts_with(word.as_bytes()),
            "bad literal"
        );
        self.at += word.len();
        value
    }

    fn expect(&mut self, b: u8) {
        assert_eq!(self.bytes[self.at], b, "expected {:?}", char::from(b));
        self.at += 1;
    }

    fn ws(&mut self) {
        while self
            .bytes
            .get(self.at)
            .is_some_and(|b| b" \t\r\n".contains(b))
        {
            self.at += 1;
        }
    }
}
