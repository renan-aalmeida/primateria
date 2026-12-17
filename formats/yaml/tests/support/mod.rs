//! A small JSON reader for the expected values, so the tests need no other
//! format crate. Like Python's `json`, it also reads `NaN`, `Infinity` and
//! `-Infinity`. It panics on malformed input: the files are ours.

/// Test values own their strings.
type Value = primateria_core::Value<'static>;

pub fn parse_json(text: &str) -> Value {
    let mut json = Json {
        s: text.as_bytes(),
        pos: 0,
    };
    let value = json.value();
    json.ws();
    assert_eq!(json.pos, json.s.len(), "trailing text after the JSON value");
    value
}

struct Json<'a> {
    s: &'a [u8],
    pos: usize,
}

impl Json<'_> {
    fn ws(&mut self) {
        while matches!(self.s.get(self.pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, literal: &str) -> bool {
        let found = self.s[self.pos..].starts_with(literal.as_bytes());
        if found {
            self.pos += literal.len();
        }
        found
    }

    fn value(&mut self) -> Value {
        self.ws();
        if self.eat("{") {
            let mut entries = Vec::new();
            while !self.eat_close("}", entries.is_empty()) {
                let key = self.string();
                self.ws();
                assert!(self.eat(":"), "expected ':' at {}", self.pos);
                entries.push((key.into(), self.value()));
            }
            return Value::Map(entries);
        }
        if self.eat("[") {
            let mut items = Vec::new();
            while !self.eat_close("]", items.is_empty()) {
                items.push(self.value());
            }
            return Value::Array(items);
        }
        for (literal, value) in [
            ("null", Value::Null),
            ("true", Value::Bool(true)),
            ("false", Value::Bool(false)),
            ("NaN", Value::Float(f64::NAN)),
            ("Infinity", Value::Float(f64::INFINITY)),
            ("-Infinity", Value::Float(f64::NEG_INFINITY)),
        ] {
            if self.eat(literal) {
                return value;
            }
        }
        if self.s[self.pos] == b'"' {
            return Value::String(self.string().into());
        }
        let start = self.pos;
        while matches!(
            self.s.get(self.pos),
            Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
        ) {
            self.pos += 1;
        }
        let number = std::str::from_utf8(&self.s[start..self.pos]).unwrap();
        if number.contains(['.', 'e', 'E']) {
            Value::Float(number.parse().unwrap())
        } else {
            Value::Int(
                number
                    .parse()
                    .unwrap_or_else(|_| panic!("bad number at {start}")),
            )
        }
    }

    /// Reads the closing bracket, or the comma before the next element.
    fn eat_close(&mut self, close: &str, first: bool) -> bool {
        self.ws();
        if self.eat(close) {
            return true;
        }
        if !first {
            assert!(self.eat(","), "expected ',' at {}", self.pos);
            self.ws();
        }
        false
    }

    fn string(&mut self) -> String {
        assert!(self.eat("\""), "expected a string at {}", self.pos);
        let mut out = String::new();
        loop {
            let rest = std::str::from_utf8(&self.s[self.pos..]).unwrap();
            let c = rest.chars().next().expect("unterminated string");
            self.pos += c.len_utf8();
            match c {
                '"' => return out,
                '\\' => {
                    let escape = self.s[self.pos];
                    self.pos += 1;
                    out.push(match escape {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\x08',
                        b'f' => '\x0C',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let mut code = self.hex4();
                            if (0xD800..0xDC00).contains(&code) {
                                assert!(self.eat("\\u"), "lone surrogate");
                                code = 0x10000 + ((code - 0xD800) << 10) + (self.hex4() - 0xDC00);
                            }
                            char::from_u32(code).expect("valid code point")
                        }
                        _ => panic!("bad escape at {}", self.pos),
                    });
                }
                c => out.push(c),
            }
        }
    }

    fn hex4(&mut self) -> u32 {
        let digits = std::str::from_utf8(&self.s[self.pos..self.pos + 4]).unwrap();
        self.pos += 4;
        u32::from_str_radix(digits, 16).unwrap()
    }
}
