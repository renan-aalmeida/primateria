#![deny(unsafe_code)]
//! Primateria Jupyter crate: notebooks (`.ipynb`, format 4) into the document
//! IR.
//!
//! Text cells are Markdown, read by the Markdown decoder, their attached
//! images put in as `data:` addresses. A code cell is a code block in the
//! notebook's language, followed by its outputs: printed text and errors as
//! code blocks, a table or other HTML as the HTML decoder reads it, a picture
//! as an image with a `data:` address (an SVG one by the text that stands for
//! it). Execution counts are left out.

use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Document, Error, Inline, Object, Probe, Result,
    Value,
};
use primateria_format_html::decode_page;
use primateria_format_json::JsonDecoder;
use primateria_format_markdown::MarkdownDecoder;

const BAD: Error = Error::Corrupt("ipynb: not a notebook");

#[derive(Debug, Default, Clone, Copy)]
pub struct IpynbProbe;

impl Probe for IpynbProbe {
    /// `Certain` for a JSON object that names both `"cells"` and
    /// `"nbformat"`, looked for in its first and last 4096 bytes, as they
    /// come first and last in the files Jupyter writes.
    fn probe(&self, input: &[u8]) -> Confidence {
        const END: usize = 4096;
        let start = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
        let has = |word: &[u8]| {
            let head = &input[..input.len().min(END)];
            let tail = &input[input.len().saturating_sub(END)..];
            [head, tail]
                .iter()
                .any(|part| part.windows(word.len()).any(|w| w == word))
        };
        if start.trim_ascii_start().starts_with(b"{") && has(b"\"nbformat\"") && has(b"\"cells\"") {
            Confidence::Certain
        } else {
            Confidence::No
        }
    }
}

/// Decodes a notebook into a document, cell after cell.
///
/// Errors: `UnsupportedFeature` for a notebook of format 3 or older;
/// `Corrupt` for JSON that is not a notebook; the JSON, Markdown and HTML
/// decoders' errors and core's limits.
#[derive(Debug, Default, Clone, Copy)]
pub struct IpynbDecoder;

impl Decoder for IpynbDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        let Object::Data(root) = JsonDecoder.decode(input, ctx)? else {
            return Err(BAD);
        };
        match get(&root, "nbformat") {
            Some(Value::Int(4)) => {}
            Some(Value::Int(_)) => return Err(Error::UnsupportedFeature("ipynb: notebook format")),
            _ => return Err(BAD),
        }
        let Some(Value::Array(cells)) = get(&root, "cells") else {
            return Err(BAD);
        };
        let language = language(&root);
        let mut blocks = Vec::new();
        let mut covered = 0;
        for cell in cells {
            let source = get(cell, "source").and_then(text).ok_or(BAD)?;
            match get(cell, "cell_type").and_then(text).as_deref() {
                Some("markdown") => {
                    let source = with_attachments(source, cell);
                    blocks.extend(nested(&MarkdownDecoder, &source, ctx)?);
                }
                Some("code") => {
                    if !source.trim().is_empty() {
                        blocks.push(code(language, &source));
                    }
                    if let Some(Value::Array(outputs)) = get(cell, "outputs") {
                        for output in outputs {
                            add_output(output, ctx, &mut covered, &mut blocks)?;
                        }
                    }
                }
                // A raw cell is for another program, such as LaTeX.
                Some("raw") => blocks.push(code("", &source)),
                _ => return Err(BAD),
            }
        }
        Ok(Object::Document(Document { blocks }))
    }
}

fn get<'v, 'a>(value: &'v Value<'a>, key: &str) -> Option<&'v Value<'a>> {
    match value {
        Value::Map(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

/// A text, which notebooks also write as the list of its lines.
fn text(value: &Value<'_>) -> Option<String> {
    let line = |value: &Value<'_>| match value {
        Value::String(text) => Some(text.to_string()),
        _ => None,
    };
    match value {
        Value::Array(lines) => lines.iter().map(line).collect(),
        value => line(value),
    }
}

fn language<'v>(root: &'v Value<'_>) -> &'v str {
    let metadata = get(root, "metadata");
    let named = |part, key| match get(get(metadata?, part)?, key)? {
        Value::String(name) => Some(&**name),
        _ => None,
    };
    named("language_info", "name")
        .or_else(|| named("kernelspec", "language"))
        .unwrap_or("")
}

fn code(info: &str, text: &str) -> Block {
    let mut text = text.to_owned();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Block::Code {
        info: info.to_owned(),
        text,
    }
}

fn nested(decoder: &dyn Decoder, text: &str, ctx: &DecodeContext<'_>) -> Result<Vec<Block>> {
    match decoder.decode(text.as_bytes(), ctx)? {
        Object::Document(document) => Ok(document.blocks),
        _ => Err(BAD),
    }
}

/// `source` with `attachment:name` replaced by the picture itself.
fn with_attachments(mut source: String, cell: &Value<'_>) -> String {
    if let Some(Value::Map(attachments)) = get(cell, "attachments") {
        for (name, kinds) in attachments {
            if let Some((_, address)) = picture(kinds) {
                source = source.replace(&format!("attachment:{name}"), &address);
            }
        }
    }
    source
}

/// The first picture of a list of the same thing in many types, and its
/// `data:` address.
fn picture(kinds: &Value<'_>) -> Option<(String, String)> {
    let Value::Map(kinds) = kinds else {
        return None;
    };
    kinds.iter().find_map(|(kind, data)| {
        let base64 = kind.starts_with("image/") && kind != "image/svg+xml";
        let data: String = text(data).filter(|_| base64)?.split_whitespace().collect();
        Some((kind.to_string(), format!("data:{kind};base64,{data}")))
    })
}

/// `covered` counts the cells covered by merged ones, over the whole notebook.
fn add_output(
    output: &Value<'_>,
    ctx: &DecodeContext<'_>,
    covered: &mut u64,
    blocks: &mut Vec<Block>,
) -> Result<()> {
    let kind = get(output, "output_type").and_then(text).ok_or(BAD)?;
    match &*kind {
        "stream" => {
            let printed = without_colours(&get(output, "text").and_then(text).ok_or(BAD)?);
            // Jupyter cuts what a program prints into pieces; one is enough.
            blocks.push(code("", &printed));
        }
        "error" => {
            let part = |key| get(output, key).and_then(text).unwrap_or_default();
            let trace = match get(output, "traceback") {
                Some(Value::Array(lines)) if !lines.is_empty() => {
                    let lines: Option<Vec<String>> = lines.iter().map(text).collect();
                    lines.ok_or(BAD)?.join("\n")
                }
                _ => format!("{}: {}", part("ename"), part("evalue")),
            };
            blocks.push(code("", &without_colours(&trace)));
        }
        _ => {
            let data = get(output, "data").ok_or(BAD)?;
            let has = |kind| get(data, kind).and_then(text);
            if let Some((_, url)) = picture(data) {
                let alt = has("text/plain").map(Inline::Text);
                blocks.push(Block::Paragraph(vec![Inline::Image {
                    url,
                    title: String::new(),
                    alt: alt.into_iter().collect(),
                    width: None,
                    height: None,
                }]));
            } else if let Some(markdown) = has("text/markdown") {
                blocks.extend(nested(&MarkdownDecoder, &markdown, ctx)?);
            } else if let Some(html) = has("text/html") {
                blocks.extend(decode_page(html.as_bytes(), ctx, covered)?.blocks);
            } else if let Some(plain) = has("text/plain") {
                blocks.push(code("", &without_colours(&plain)));
            } else {
                // Widgets and data for scripts, with no text to show.
                return Err(Error::UnsupportedFeature("ipynb: output type"));
            }
        }
    }
    Ok(())
}

/// Text without the escape codes that colour it in a terminal.
fn without_colours(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("\u{1b}[") {
        out.push_str(before);
        let end = after.find(|c: char| !matches!(c, '0'..='9' | ';' | '?'));
        let last = end.and_then(|end| after[end..].chars().next().map(|c| end + c.len_utf8()));
        rest = &after[last.unwrap_or(after.len())..];
    }
    out.push_str(rest);
    out
}
