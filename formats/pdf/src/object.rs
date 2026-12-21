//! PDF objects and the lexer that files, object streams, content streams and
//! character maps share.

use std::collections::BTreeMap;
use std::ops::Range;

use primateria_core::{Error, Result};

/// Arrays and dictionaries nested deeper than this are taken as damage.
const MAX_DEPTH: u32 = 64;

pub(crate) type Dict = BTreeMap<Vec<u8>, Obj>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Obj {
    Null,
    Bool(bool),
    Num(f64),
    Str(Vec<u8>),
    Name(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    /// A stream's dictionary and where its data is in the input.
    Stream(Dict, Range<usize>),
    /// An indirect object's number.
    Ref(u32),
}

impl Obj {
    pub(crate) fn num(&self) -> Option<f64> {
        match self {
            Obj::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub(crate) fn name(&self) -> Option<&[u8]> {
        match self {
            Obj::Name(name) => Some(name),
            _ => None,
        }
    }

    /// The dictionary, or a stream's.
    pub(crate) fn dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(dict) | Obj::Stream(dict, _) => Some(dict),
            _ => None,
        }
    }

    pub(crate) fn array(&self) -> &[Obj] {
        match self {
            Obj::Array(items) => items,
            _ => &[],
        }
    }
}

pub(crate) enum Token<'a> {
    Obj(Obj),
    /// Any other word: an operator, or `obj`, `stream`, `endobj`.
    Op(&'a [u8]),
}

pub(crate) struct Lexer<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) pos: usize,
    /// Whether `12 0 R` is a reference: in a file it is, in a content stream not.
    refs: bool,
    /// Objects this lexer may still make.
    pub(crate) left: u64,
}

pub(crate) fn is_space(byte: u8) -> bool {
    matches!(byte, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

fn is_regular(byte: u8) -> bool {
    !is_space(byte)
        && !matches!(
            byte,
            b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
        )
}

fn hex(byte: u8) -> Option<u8> {
    char::from(byte).to_digit(16).map(|digit| digit as u8)
}

const SYNTAX: Error = Error::Corrupt("pdf: bad syntax");

impl<'a> Lexer<'a> {
    pub(crate) fn new(bytes: &'a [u8], pos: usize, refs: bool, left: u64) -> Self {
        Lexer {
            bytes,
            pos,
            refs,
            left,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    /// The bytes from here that `keep` accepts.
    fn take(&mut self, keep: fn(u8) -> bool) -> &'a [u8] {
        let rest = self.bytes.get(self.pos..).unwrap_or_default();
        let len = rest.iter().position(|&b| !keep(b)).unwrap_or(rest.len());
        self.pos += len;
        &rest[..len]
    }

    pub(crate) fn skip_space(&mut self) {
        self.take(is_space);
        while self.peek() == Some(b'%') {
            self.take(|b| b != b'\n' && b != b'\r');
            self.take(is_space);
        }
    }

    /// The next object or word; `None` at the end.
    pub(crate) fn next_token(&mut self) -> Result<Option<Token<'a>>> {
        self.token(0)
    }

    fn token(&mut self, depth: u32) -> Result<Option<Token<'a>>> {
        self.skip_space();
        let Some(byte) = self.peek() else {
            return Ok(None);
        };
        if self.left == 0 {
            return Err(Error::LimitExceeded("data nodes"));
        }
        self.left -= 1;
        if depth > MAX_DEPTH {
            return Err(SYNTAX);
        }
        let obj = match byte {
            b'/' => {
                self.pos += 1;
                Obj::Name(self.name())
            }
            b'(' => Obj::Str(self.string()?),
            b'[' => {
                self.pos += 1;
                Obj::Array(self.array(depth)?)
            }
            b'<' if self.bytes.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Obj::Dict(self.dict(depth)?)
            }
            b'<' => Obj::Str(self.hex_string()?),
            _ if is_regular(byte) => match self.take(is_regular) {
                b"null" => Obj::Null,
                b"true" => Obj::Bool(true),
                b"false" => Obj::Bool(false),
                word if word
                    .iter()
                    .all(|b| matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.')) =>
                {
                    self.reference(word).unwrap_or(Obj::Num(number(word)))
                }
                word => return Ok(Some(Token::Op(word))),
            },
            _ => return Err(SYNTAX),
        };
        Ok(Some(Token::Obj(obj)))
    }

    /// `word` as the start of `12 0 R`, moving past it if it is one.
    fn reference(&mut self, word: &[u8]) -> Option<Obj> {
        if !self.refs || !word.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let end = self.pos;
        let spaced = !self.take(is_space).is_empty();
        let generation = self.take(|b| b.is_ascii_digit());
        if spaced && !generation.is_empty() && !self.take(is_space).is_empty() {
            if let b"R" = self.take(is_regular) {
                return std::str::from_utf8(word).ok()?.parse().ok().map(Obj::Ref);
            }
        }
        self.pos = end;
        None
    }

    fn name(&mut self) -> Vec<u8> {
        let raw = self.take(is_regular);
        let mut name = Vec::with_capacity(raw.len());
        let mut at = 0;
        while let Some(&byte) = raw.get(at) {
            let escaped = |i| raw.get(at + i).copied().and_then(hex);
            match (byte, escaped(1), escaped(2)) {
                (b'#', Some(high), Some(low)) => {
                    name.push(high << 4 | low);
                    at += 3;
                }
                _ => {
                    name.push(byte);
                    at += 1;
                }
            }
        }
        name
    }

    fn array(&mut self, depth: u32) -> Result<Vec<Obj>> {
        let mut items = Vec::new();
        loop {
            self.skip_space();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(items);
            }
            match self.token(depth + 1)? {
                Some(Token::Obj(obj)) => items.push(obj),
                _ => return Err(SYNTAX),
            }
        }
    }

    fn dict(&mut self, depth: u32) -> Result<Dict> {
        let mut dict = Dict::new();
        loop {
            self.skip_space();
            if self.bytes[self.pos..].starts_with(b">>") {
                self.pos += 2;
                return Ok(dict);
            }
            let Some(Token::Obj(Obj::Name(key))) = self.token(depth + 1)? else {
                return Err(SYNTAX);
            };
            let Some(Token::Obj(value)) = self.token(depth + 1)? else {
                return Err(SYNTAX);
            };
            dict.insert(key, value);
        }
    }

    fn hex_string(&mut self) -> Result<Vec<u8>> {
        self.pos += 1;
        let digits: Vec<u8> = self
            .take(|b| b != b'>')
            .iter()
            .filter(|&&b| !is_space(b))
            .map(|&b| hex(b).ok_or(SYNTAX))
            .collect::<Result<_>>()?;
        if self.peek().is_none() {
            return Err(SYNTAX);
        }
        self.pos += 1;
        // An odd last digit stands for itself and a 0.
        Ok(digits
            .chunks(2)
            .map(|pair| pair[0] << 4 | pair.get(1).copied().unwrap_or(0))
            .collect())
    }

    fn string(&mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut open = 0u32;
        while let Some(byte) = self.peek() {
            self.pos += 1;
            match byte {
                b'(' => {
                    open += 1;
                    if open == 1 {
                        continue;
                    }
                }
                b')' => {
                    open -= 1;
                    if open == 0 {
                        return Ok(out);
                    }
                }
                b'\\' => {
                    out.extend(self.escape());
                    continue;
                }
                _ => {}
            }
            out.push(byte);
        }
        Err(SYNTAX)
    }

    /// What follows a backslash; `None` for an escaped line ending.
    fn escape(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(match byte {
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'b' => 8,
            b'f' => 12,
            b'0'..=b'7' => {
                let mut code = u32::from(byte - b'0');
                for _ in 0..2 {
                    let Some(digit @ b'0'..=b'7') = self.peek() else {
                        break;
                    };
                    code = code * 8 + u32::from(digit - b'0');
                    self.pos += 1;
                }
                code as u8
            }
            b'\r' => {
                if self.peek() == Some(b'\n') {
                    self.pos += 1;
                }
                return None;
            }
            b'\n' => return None,
            other => other,
        })
    }
}

/// A number as readers take it: some producers write `--5` or `0.-13`, which count
/// up to the misplaced sign.
fn number(word: &[u8]) -> f64 {
    let text = std::str::from_utf8(word).unwrap_or_default();
    text.parse().unwrap_or_else(|_| {
        let negative = text.starts_with('-');
        let digits = text.trim_start_matches(['-', '+']);
        let end = digits.find(['-', '+']).unwrap_or(digits.len());
        let value: f64 = digits[..end].parse().unwrap_or(0.0);
        if negative {
            -value
        } else {
            value
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str, refs: bool) -> Result<Obj> {
        match Lexer::new(input.as_bytes(), 0, refs, 100).next_token()? {
            Some(Token::Obj(obj)) => Ok(obj),
            _ => Err(SYNTAX),
        }
    }

    #[test]
    fn reads_every_kind_of_object() {
        let obj = parse(
            "<</A#20b[1 -.5 +3 12 0 R]/S(a\\(\\101\\\n(n)) /H<4 1 5>/N null %x\n/T true>>",
            true,
        )
        .unwrap();
        let dict = obj.dict().unwrap();
        assert_eq!(
            dict[&b"A b"[..]],
            Obj::Array(vec![
                Obj::Num(1.0),
                Obj::Num(-0.5),
                Obj::Num(3.0),
                Obj::Ref(12)
            ])
        );
        assert_eq!(dict[&b"S"[..]], Obj::Str(b"a(A(n)".to_vec()));
        assert_eq!(dict[&b"H"[..]], Obj::Str(b"AP".to_vec()));
        assert_eq!(dict[&b"N"[..]], Obj::Null);
        assert_eq!(dict[&b"T"[..]], Obj::Bool(true));
    }

    #[test]
    fn references_are_only_read_in_files() {
        assert_eq!(
            parse("[1 0 RG]", true).unwrap_err().to_string(),
            SYNTAX.to_string()
        );
        assert_eq!(
            parse("[1 0]", true).unwrap(),
            Obj::Array(vec![Obj::Num(1.0), Obj::Num(0.0)])
        );
        assert!(parse("[1 0 R]", false).is_err());
    }

    #[test]
    fn misplaced_signs_end_a_number() {
        assert_eq!(number(b"--5"), -5.0);
        assert_eq!(number(b"0.-13"), 0.0);
        assert_eq!(number(b"12-3"), 12.0);
        assert_eq!(number(b"."), 0.0);
    }

    #[test]
    fn damage_and_limits_are_errors() {
        for bad in ["(open", "<41", "<4x>", "[1", "<</A>>", "<<1 2>>", ")"] {
            assert!(matches!(parse(bad, true), Err(Error::Corrupt(_))), "{bad}");
        }
        assert!(matches!(
            parse(&"[".repeat(90), true),
            Err(Error::Corrupt(_))
        ));
        let many = format!("[{}]", "0 ".repeat(200));
        assert!(matches!(
            parse(&many, true),
            Err(Error::LimitExceeded("data nodes"))
        ));
    }
}
