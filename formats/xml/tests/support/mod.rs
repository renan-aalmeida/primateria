//! A test-only JSON reader for the oracle files. It reads objects, arrays and
//! strings, all the Primateria XML convention produces, and panics on anything
//! else. Format crates never depend on each other, so this is not
//! `primateria-format-json`.

/// Test values own their strings.
type Value = primateria_core::Value<'static>;

pub fn parse(text: &str) -> Value {
    let mut reader = Reader { text, pos: 0 };
    let value = reader.value();
    reader.space();
    assert_eq!(reader.pos, text.len(), "JSON: trailing data");
    value
}

struct Reader<'a> {
    text: &'a str,
    pos: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, byte: u8) {
        self.space();
        assert_eq!(self.peek(), Some(byte), "JSON: at byte {}", self.pos);
        self.pos += 1;
    }

    /// After an item: true for `,`, false for `close`.
    fn more(&mut self, close: u8) -> bool {
        self.space();
        if self.peek() == Some(b',') {
            self.pos += 1;
            return true;
        }
        self.expect(close);
        false
    }

    fn value(&mut self) -> Value {
        self.space();
        match self.peek() {
            Some(b'{') => {
                self.pos += 1;
                let mut map = Vec::new();
                self.space();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Value::Map(map);
                }
                loop {
                    self.space();
                    let key = self.string();
                    self.expect(b':');
                    map.push((key.into(), self.value()));
                    if !self.more(b'}') {
                        return Value::Map(map);
                    }
                }
            }
            Some(b'[') => {
                self.pos += 1;
                let mut items = Vec::new();
                self.space();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Value::Array(items);
                }
                loop {
                    items.push(self.value());
                    if !self.more(b']') {
                        return Value::Array(items);
                    }
                }
            }
            Some(b'"') => Value::String(self.string().into()),
            other => panic!("JSON: unsupported value at byte {}: {other:?}", self.pos),
        }
    }

    fn string(&mut self) -> String {
        self.expect(b'"');
        let mut out = String::new();
        loop {
            let rest = &self.text[self.pos..];
            let end = rest.find(['"', '\\']).expect("JSON: unterminated string");
            out.push_str(&rest[..end]);
            self.pos += end + 1;
            if rest.as_bytes()[end] == b'"' {
                return out;
            }
            let escape = self.peek().expect("JSON: escape");
            self.pos += 1;
            out.push(match escape {
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\u{8}',
                b'f' => '\u{C}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => {
                    let high = self.hex4();
                    let code = if (0xD800..0xDC00).contains(&high) {
                        self.expect(b'\\');
                        self.expect(b'u');
                        0x10000 + ((high - 0xD800) << 10) + (self.hex4() - 0xDC00)
                    } else {
                        high
                    };
                    char::from_u32(code).expect("JSON: code point")
                }
                other => panic!("JSON: bad escape {other}"),
            });
        }
    }

    fn hex4(&mut self) -> u32 {
        let digits = &self.text[self.pos..self.pos + 4];
        self.pos += 4;
        u32::from_str_radix(digits, 16).expect("JSON: \\u digits")
    }
}
