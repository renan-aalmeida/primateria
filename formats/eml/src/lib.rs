#![deny(unsafe_code)]
//! Primateria EML crate: e-mail messages (`.eml`, RFC 5322 and MIME) into the
//! document IR.
//!
//! The subject is the title, then come the sender, the recipients, the date
//! and the names of the attached files, then the message: the HTML version
//! when there is one, read by the HTML decoder, or else the plain text. A
//! message inside of it, returned to the sender or in a digest, comes last,
//! after its subject, sender and date. The attached files themselves are left
//! out, but for pictures the HTML shows, which become `data:` addresses.

mod mime;

use std::collections::{HashMap, HashSet};

use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Document, Error, Inline, Limits, Object, Probe,
    Result,
};
use primateria_format_html::decode_page;
use primateria_format_text::TextDecoder;

use mime::{charset_text, header_text, Part};

#[derive(Debug, Default, Clone, Copy)]
pub struct EmlProbe;

impl Probe for EmlProbe {
    /// `Certain` when the text starts with header lines, a `From` and one that
    /// only mail has (`Message-ID`, `MIME-Version`, `Received`, `Return-Path`
    /// or `Delivered-To`) among them; `Weak` with `From` and two of `To`,
    /// `Subject` and `Date`.
    fn probe(&self, input: &[u8]) -> Confidence {
        let part = first_message(&input[..input.len().min(16384)]);
        let has = |name: &str| part.header(name).is_some();
        if !part.headers_first || !has("from") {
            return Confidence::No;
        }
        let mail = [
            "message-id",
            "mime-version",
            "received",
            "return-path",
            "delivered-to",
        ];
        if mail.iter().any(|name| has(name)) {
            Confidence::Certain
        } else if ["to", "subject", "date"]
            .iter()
            .filter(|name| has(name))
            .count()
            >= 2
        {
            Confidence::Weak
        } else {
            Confidence::No
        }
    }
}

/// Decodes one message.
///
/// Errors: `Corrupt` for input that does not start with header lines, or a
/// message with parts but no boundary between them; `UnsupportedFeature` for
/// an encrypted message, and for a character set other than UTF-8, US-ASCII,
/// ISO-8859-1, ISO-8859-15 and Windows-1252; the HTML decoder's errors and
/// core's limits, `check_data_depth` for parts inside parts among them.
#[derive(Debug, Default, Clone, Copy)]
pub struct EmlDecoder;

impl Decoder for EmlDecoder {
    fn decode<'a>(&self, input: &'a [u8], ctx: &DecodeContext<'_>) -> Result<Object<'a>> {
        ctx.limits().check_input_len(input.len())?;
        let message = first_message(input);
        if !message.headers_first {
            return Err(Error::Corrupt("eml: no headers"));
        }
        let mut body = Body::default();
        body.read(&message, ctx, 1)?;
        let mut blocks = Vec::new();
        if let Some(subject) = message.header("subject") {
            let subject = header_text(&subject)?;
            if !subject.is_empty() {
                blocks.push(Block::Heading {
                    level: 1,
                    content: vec![Inline::Text(subject)],
                });
            }
        }
        let mut about = Vec::new();
        for name in ["From", "To", "Cc", "Date"] {
            if let Some(value) = message.header(&name.to_ascii_lowercase()) {
                add_line(&mut about, name, header_text(&value)?);
            }
        }
        let mut shown = HashSet::new();
        let mut texts = Vec::new();
        let mut covered = 0;
        for (html, text) in &body.texts {
            let text = with_pictures(text, &body.pictures, &mut shown, ctx.limits())?;
            if *html {
                texts.extend(decode_page(text.as_bytes(), ctx, &mut covered)?.blocks);
            } else if let Object::Document(document) = TextDecoder.decode(text.as_bytes(), ctx)? {
                texts.extend(document.blocks);
            }
        }
        let files = body.files.iter().filter(|(id, _)| !shown.contains(&**id));
        let files: Vec<&str> = files.map(|(_, name)| &**name).collect();
        if !files.is_empty() {
            add_line(&mut about, "Attachments", files.join(", "));
        }
        if !about.is_empty() {
            blocks.push(Block::Paragraph(about));
        }
        blocks.append(&mut texts);
        Ok(Object::Document(Document { blocks }))
    }
}

/// `text` with each `cid:` address of a picture replaced by the picture, whose
/// name goes into `shown`.
fn with_pictures<'t>(
    text: &'t str,
    pictures: &HashMap<String, String>,
    shown: &mut HashSet<&'t str>,
    limits: &Limits,
) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("cid:") {
        out.push_str(&rest[..at]);
        let id = &rest[at + 4..];
        let end = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '>' | ')');
        let id = &id[..id.find(end).unwrap_or(id.len())];
        match pictures.get(id) {
            Some(address) => {
                shown.insert(id);
                out.push_str(address);
            }
            None => out.push_str(&rest[at..at + 4 + id.len()]),
        }
        limits.check_input_len(out.len())?;
        rest = &rest[at + 4 + id.len()..];
    }
    Ok(out + rest)
}

/// The message, without the line `From ...` that one taken from a mailbox file
/// keeps before its headers.
fn first_message(input: &[u8]) -> Part<'_> {
    let line = input.split_inclusive(|&b| b == b'\n').next();
    let line = line.filter(|line| line.starts_with(b"From "));
    Part::parse(&input[line.map_or(0, <[u8]>::len)..])
}

fn add_line(about: &mut Vec<Inline>, name: &str, value: String) {
    if !about.is_empty() {
        about.push(Inline::HardBreak);
    }
    about.push(Inline::Strong(vec![Inline::Text(format!("{name}:"))]));
    about.push(Inline::Text(format!(" {value}")));
}

/// What the parts of a message add up to.
#[derive(Default)]
struct Body {
    /// Texts to show, and whether each is HTML.
    texts: Vec<(bool, String)>,
    /// `Content-ID` and `data:` address.
    pictures: HashMap<String, String>,
    /// `Content-ID`, or nothing, and name of the other parts.
    files: Vec<(String, String)>,
}

impl Body {
    fn read(&mut self, part: &Part<'_>, ctx: &DecodeContext<'_>, depth: u32) -> Result<()> {
        ctx.limits().check_data_depth(depth)?;
        let (kind, params) = part.content_type();
        let param = |name: &str| params.iter().find(|(n, _)| n == name).map(|(_, v)| &**v);
        let (disposition, about) = part.parameters("content-disposition");
        let file = about.iter().chain(&params);
        let file = file.clone().find(|(n, _)| n == "filename" || n == "name");
        if let Some(kind) = kind.strip_prefix("multipart/") {
            if kind == "encrypted" {
                return Err(Error::UnsupportedFeature("eml: encrypted message"));
            }
            let boundary = param("boundary").ok_or(Error::Corrupt("eml: no boundary"))?;
            let mut parts = part.split(boundary);
            if kind == "digest" {
                parts.iter_mut().for_each(Part::default_to_message);
            }
            if kind != "alternative" {
                for part in &parts {
                    self.read(part, ctx, depth + 1)?;
                }
                return Ok(());
            }
            // The same message in several ways; one with HTML is the fullest.
            let mut best = Body::default();
            for part in &parts {
                let mut body = Body::default();
                body.read(part, ctx, depth + 1)?;
                let html = |body: &Body| body.texts.iter().any(|(html, _)| *html);
                if !body.texts.is_empty() && (best.texts.is_empty() || !html(&best)) {
                    std::mem::swap(&mut best, &mut body);
                }
                // Files next to a version that is not shown are still there.
                self.files.append(&mut body.files);
            }
            self.texts.append(&mut best.texts);
            self.pictures.extend(best.pictures);
            self.files.append(&mut best.files);
            return Ok(());
        }
        if kind.contains("pkcs7-mime") && param("smime-type") != Some("signed-data") {
            return Err(Error::UnsupportedFeature("eml: encrypted message"));
        }
        if kind == "message/rfc822" && disposition != "attachment" {
            // A message sent along: who it is from, then what it says.
            let content = part.content();
            let message = Part::parse(&content);
            let mut head = String::new();
            for name in ["Subject", "From", "Date"] {
                if let Some(value) = message.header(&name.to_ascii_lowercase()) {
                    head.push_str(&format!("{name}: {}\n", header_text(&value)?));
                }
            }
            self.texts.push((false, head));
            return self.read(&message, ctx, depth + 1);
        }
        let html = kind == "text/html";
        if (html || kind == "text/plain") && disposition != "attachment" && file.is_none() {
            let text = charset_text(&part.content(), param("charset").unwrap_or(""))?;
            self.texts.push((html, text));
            return Ok(());
        }
        let id = part.header("content-id").unwrap_or_default();
        let id = id.trim().trim_matches(['<', '>']).to_owned();
        if kind.starts_with("image/") && !id.is_empty() {
            let base64 = part.header("content-transfer-encoding");
            if base64.is_some_and(|name| name.trim().eq_ignore_ascii_case("base64")) {
                let data = part.body.iter().filter(|b| !b.is_ascii_whitespace());
                let data: String = data.map(|&b| char::from(b)).collect();
                self.pictures
                    .insert(id.clone(), format!("data:{kind};base64,{data}"));
            }
        }
        let name = match file {
            Some((_, name)) => header_text(name)?,
            // A signature, or a message sent along.
            None => kind.clone(),
        };
        self.files.push((id, name));
        Ok(())
    }
}
