//! A test-only JSON reader for the Python oracle files: arrays, objects and
//! strings, which is all `csv.DictReader` rows hold. It panics on anything
//! else; format crates never depend on each other, so the json crate is out.

/// Test values own their strings.
type Value = primateria_core::Value<'static>;

pub fn parse_json(text: &str) -> Value {
    let mut parser = Parser {
        chars: text.chars().collect(),
        pos: 0,
    };
    let value = parser.value();
    parser.skip_space();
    assert_eq!(parser.pos, parser.chars.len(), "trailing JSON text");
    value
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn next(&mut self) -> char {
        let c = self.chars[self.pos];
        self.pos += 1;
        c
    }

    fn skip_space(&mut self) {
        while self
            .chars
            .get(self.pos)
            .is_some_and(|c| c.is_ascii_whitespace())
        {
            self.pos += 1;
        }
    }

    /// The next non-space character, consumed when it is `want`.
    fn eat(&mut self, want: char) -> bool {
        self.skip_space();
        let found = self.chars[self.pos] == want;
        self.pos += usize::from(found);
        found
    }

    fn value(&mut self) -> Value {
        self.skip_space();
        match self.next() {
            '"' => Value::String(self.string().into()),
            '[' => {
                let mut items = Vec::new();
                while !self.eat(']') {
                    if !items.is_empty() {
                        assert!(self.eat(','), "expected , in array");
                    }
                    items.push(self.value());
                }
                Value::Array(items)
            }
            '{' => {
                let mut entries = Vec::new();
                while !self.eat('}') {
                    if !entries.is_empty() {
                        assert!(self.eat(','), "expected , in object");
                    }
                    assert!(self.eat('"'), "expected a key");
                    let key = self.string();
                    assert!(self.eat(':'), "expected :");
                    entries.push((key.into(), self.value()));
                }
                Value::Map(entries)
            }
            other => panic!("unsupported JSON value starting with {other:?}"),
        }
    }

    /// The rest of a string whose opening quote is consumed.
    fn string(&mut self) -> String {
        let mut out = String::new();
        loop {
            match self.next() {
                '"' => return out,
                '\\' => match self.next() {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'u' => {
                        let mut unit = self.hex4();
                        if (0xD800..0xDC00).contains(&unit) {
                            assert_eq!((self.next(), self.next()), ('\\', 'u'));
                            unit = 0x10000 + ((unit - 0xD800) << 10) + (self.hex4() - 0xDC00);
                        }
                        out.push(char::from_u32(unit).expect("valid \\u escape"));
                    }
                    other => out.push(other),
                },
                c => out.push(c),
            }
        }
    }

    fn hex4(&mut self) -> u32 {
        (0..4).fold(0, |acc, _| {
            acc * 16 + self.next().to_digit(16).expect("hex digit")
        })
    }
}

#[test]
fn reads_what_python_json_dumps_writes() {
    let value =
        parse_json("[\n{\"a\": \"x\\\"y\\\\z\\n\\r\\t\\u0001\\ud83d\\ude00/\\/é\"},\n{}, []\n]\n");
    let expected = Value::Array(vec![
        Value::Map(vec![(
            "a".into(),
            Value::String("x\"y\\z\n\r\t\u{1}\u{1F600}//é".into()),
        )]),
        Value::Map(vec![]),
        Value::Array(vec![]),
    ]);
    assert_eq!(value, expected);
}
