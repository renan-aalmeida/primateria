use primateria_core::{Confidence, Probe};

/// The probe reads at most this much of the input.
const HEAD: usize = 64 * 1024;

#[derive(Debug, Default, Clone, Copy)]
pub struct TomlProbe;

impl Probe for TomlProbe {
    /// `Weak` when the first line that is neither blank nor a comment is a
    /// whole `[table]` or `[[array]]` header, or starts `key =`, with bare,
    /// quoted or dotted keys. `No` on a NUL byte or invalid UTF-8 in the
    /// first 64 KiB, and on anything else: JSON (`{...}`, `[1, 2]`), YAML
    /// (`key: value`, `- item`), CSV. A one-line `[1]` or `["a"]` is both a
    /// JSON array and a TOML header; JSON is registered first and wins.
    fn probe(&self, input: &[u8]) -> Confidence {
        let head = &input[..input.len().min(HEAD)];
        if head.contains(&0) {
            return Confidence::No;
        }
        let text = match std::str::from_utf8(head) {
            Ok(text) => text,
            // A character cut by the end of the head is fine.
            Err(err) if err.error_len().is_none() => {
                std::str::from_utf8(&head[..err.valid_up_to()]).unwrap_or_default()
            }
            Err(_) => return Confidence::No,
        };
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let first = text
            .lines()
            .map(|line| line.trim_start_matches([' ', '\t']))
            .find(|line| !line.is_empty() && !line.starts_with('#'));
        match first {
            Some(line) if looks_like_toml(line) => Confidence::Weak,
            _ => Confidence::No,
        }
    }
}

fn looks_like_toml(line: &str) -> bool {
    if let Some(inner) = line.strip_prefix("[[") {
        return header_closes(inner, "]]");
    }
    if let Some(inner) = line.strip_prefix('[') {
        return header_closes(inner, "]");
    }
    after_key(line).is_some_and(|rest| rest.starts_with('='))
}

/// `inner` is ` key ]` then only whitespace or a comment.
fn header_closes(inner: &str, close: &str) -> bool {
    after_key(trim_ws(inner))
        .and_then(|rest| rest.strip_prefix(close))
        .is_some_and(|rest| {
            let rest = trim_ws(rest);
            rest.is_empty() || rest.starts_with('#')
        })
}

/// What follows a bare, quoted or dotted key and its whitespace; `None` if
/// `s` does not start with one.
fn after_key(s: &str) -> Option<&str> {
    let mut rest = s;
    loop {
        rest = match rest.as_bytes().first()? {
            b'"' => {
                let bytes = rest.as_bytes();
                let mut at = 1;
                loop {
                    match bytes.get(at)? {
                        b'\\' => at += 2,
                        b'"' => break,
                        _ => at += 1,
                    }
                }
                rest.get(at + 1..)?
            }
            b'\'' => {
                let end = rest[1..].find('\'')?;
                &rest[end + 2..]
            }
            b if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-') => {
                rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            }
            _ => return None,
        };
        rest = trim_ws(rest);
        match rest.strip_prefix('.') {
            Some(after) => rest = trim_ws(after),
            None => return Some(rest),
        }
    }
}

fn trim_ws(s: &str) -> &str {
    s.trim_start_matches([' ', '\t'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_first_lines_are_weak() {
        for text in [
            "a = 1",
            "  key=\"v\"",
            "a.b . c = 1",
            "\"quoted key\" = 1",
            "'lit'.\"q\\\"x\".bare = 1",
            "[package]",
            "[[bin]]  # comment",
            "[ a . \"b\" . 'c' ]",
            "[\"quoted\"]",
            "\u{feff}# header comment\n\n   \n[tool.ruff]\nx = 1",
            "\r\n# c\r\nname = \"x\"\r\n",
        ] {
            assert_eq!(
                TomlProbe.probe(text.as_bytes()),
                Confidence::Weak,
                "{text:?}"
            );
        }
    }

    #[test]
    fn other_text_is_no() {
        for text in [
            "",
            "# only a comment\n",
            "{\"a\": 1}",
            "[1, 2, 3]",
            "[\"a\", \"b\"]",
            "[\n  1\n]",
            "[{\"a\": 1}]",
            "key: value",
            "- item\n- other",
            "---\na: 1",
            "a,b,c\n1,2,3",
            "<?xml version=\"1.0\"?>",
            "[a]]",
            "[[a]",
            "[a] b = 1",
            "\"unterminated = 1",
            "just words",
        ] {
            assert_eq!(TomlProbe.probe(text.as_bytes()), Confidence::No, "{text:?}");
        }
    }

    #[test]
    fn nul_and_invalid_utf8_are_no() {
        assert_eq!(TomlProbe.probe(b"a = 1\0"), Confidence::No);
        assert_eq!(TomlProbe.probe(b"a = \"\xFF\""), Confidence::No);
        assert_eq!(TomlProbe.probe(b"\xFF\xFEa\0=\0"), Confidence::No);
        // A character cut by the 64 KiB head is not invalid UTF-8.
        let mut cut = b"a = \"".to_vec();
        cut.resize(HEAD - 1, b'x');
        cut.extend_from_slice("é\"".as_bytes());
        assert_eq!(TomlProbe.probe(&cut), Confidence::Weak);
    }
}
