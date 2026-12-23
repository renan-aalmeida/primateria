use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Error, Inline, Limits, Object, Probe, Result,
};
use primateria_format_eml::{EmlDecoder, EmlProbe};

const HTML: &[u8] = include_bytes!("fixtures/eml-html.eml");
const PLAIN: &[u8] = include_bytes!("fixtures/eml-plain.eml");

fn decode(input: &[u8]) -> Result<Vec<Block>> {
    match EmlDecoder.decode(input, &DecodeContext::new(&Limits::default()))? {
        Object::Document(document) => Ok(document.blocks),
        other => panic!("{other:?}"),
    }
}

fn text(text: &str) -> Inline {
    Inline::Text(text.to_owned())
}

/// The subject, then the lines about the message.
fn head(subject: &str, lines: &[(&str, &str)]) -> Vec<Block> {
    let mut about = Vec::new();
    for (name, value) in lines {
        if !about.is_empty() {
            about.push(Inline::HardBreak);
        }
        about.push(Inline::Strong(vec![text(&format!("{name}:"))]));
        about.push(text(&format!(" {value}")));
    }
    let title = Block::Heading {
        level: 1,
        content: vec![text(subject)],
    };
    vec![title, Block::Paragraph(about)]
}

#[test]
fn html_with_a_picture_and_attachments() {
    let blocks = decode(HTML).unwrap();
    let expected = head(
        "Reunião de março: orçamento e próximos passos para a equipe inteira do projeto",
        &[
            ("From", "João Conceição <joao@example.com>"),
            ("To", "Ana <ana@example.com>, Zoë <zoe@example.org>"),
            ("Date", "Tue, 01 Dec 2026 10:00:00 -0300"),
            ("Attachments", "orçamento 2026.pdf, dados.csv"),
        ],
    );
    assert_eq!(blocks[..2], expected);
    assert_eq!(
        blocks[2],
        Block::Heading {
            level: 2,
            content: vec![text("Olá")],
        }
    );
    let Block::Paragraph(content) = &blocks[3] else {
        panic!("{blocks:?}");
    };
    assert_eq!(
        content[..2],
        [text("Versão "), Inline::Strong(vec![text("em HTML")])]
    );
    assert!(matches!(
        &content[content.len() - 1],
        Inline::Image { url, .. } if url.starts_with("data:image/png;base64,iVBORw0KGgo")
    ));
    assert_eq!(blocks.len(), 4);
}

#[test]
fn plain_text_in_quoted_printable() {
    let mut expected = head(
        "Café à tarde",
        &[
            ("From", "Bia <bia@example.com>"),
            ("To", "ana@example.com"),
            ("Cc", "André <andre@example.com>, caio@example.com"),
            ("Date", "Wed, 2 Dec 2026 15:04:05 +0000"),
        ],
    );
    expected.push(Block::Paragraph(vec![text(
        "Café às 15h? Uma linha comprida.",
    )]));
    expected.push(Block::Paragraph(vec![text("> Pode ser.")]));
    assert_eq!(decode(PLAIN).unwrap(), expected);
}

#[test]
fn a_digest_out_of_a_mailbox_file() {
    let input = b"From x@example.com Tue Dec  1 10:00:00 2026\nFrom: a\nTo: b\nSubject: c\n\
        Content-Type: multipart/digest; boundary=x\n\n--x\n\nFrom: d\nSubject: e\n\nf\n--x--";
    assert_eq!(EmlProbe.probe(input), Confidence::Weak);
    let mut expected = head("c", &[("From", "a"), ("To", "b")]);
    expected.push(Block::Paragraph(vec![
        text("Subject: e"),
        Inline::HardBreak,
        text("From: d"),
    ]));
    expected.push(Block::Paragraph(vec![text("f")]));
    assert_eq!(decode(input).unwrap(), expected);
}

#[test]
fn probe_knows_mail_by_its_headers() {
    assert_eq!(EmlProbe.probe(HTML), Confidence::Certain);
    assert_eq!(EmlProbe.probe(PLAIN), Confidence::Certain);
    let weak = b"From: a\nTo: b\nSubject: c\n\nd";
    assert_eq!(EmlProbe.probe(weak), Confidence::Weak);
    for other in [
        &b"From: a\n\nb"[..],
        b"to: x\ndate: y\n",
        b"a,b\n1,2\n",
        b"",
    ] {
        assert_eq!(EmlProbe.probe(other), Confidence::No);
    }
}

#[test]
fn covered_cells_count_over_all_the_parts() {
    let limits = Limits {
        max_data_nodes: 100,
        ..Limits::default()
    };
    // Each part has 59 covered cells.
    let part = "--x\nContent-Type: text/html\n\n<table><tr><td colspan=60>a<td>b</table>\n";
    let read = |parts: usize| {
        let mail = "From: a\nContent-Type: multipart/mixed; boundary=x\n\n".to_owned()
            + &part.repeat(parts)
            + "--x--";
        EmlDecoder
            .decode(mail.as_bytes(), &DecodeContext::new(&limits))
            .map(|_| ())
    };
    assert!(read(1).is_ok());
    assert!(matches!(read(2), Err(Error::LimitExceeded("data nodes"))));
}

#[test]
fn refusals_and_messages_that_were_cut() {
    let mail = |rest: &str| decode(format!("From: a\n{rest}").as_bytes());
    let encrypted = "Content-Type: multipart/encrypted; boundary=x\n\n--x\n\na\n--x--";
    assert!(matches!(mail(encrypted), Err(Error::UnsupportedFeature(_))));
    let japanese = "Content-Type: text/plain; charset=iso-2022-jp\n\na";
    assert!(matches!(mail(japanese), Err(Error::UnsupportedFeature(_))));
    assert!(matches!(
        mail("Content-Type: multipart/mixed\n\na"),
        Err(Error::Corrupt(_))
    ));
    assert!(matches!(
        decode(b"\n\na"),
        Err(Error::Corrupt("eml: no headers"))
    ));
    let deep: String = (0..200)
        .map(|n| format!("Content-Type: multipart/mixed; boundary=b{n}\n\n--b{n}\n"))
        .collect();
    assert!(matches!(
        mail(&deep),
        Err(Error::LimitExceeded("data depth"))
    ));
    // A picture shown again and again cannot fill the memory.
    let picture = format!(
        "Content-Type: multipart/related; boundary=x\n\n--x\nContent-Type: text/html\n\n{}\n--x\n\
         Content-Type: image/png\nContent-ID: <p>\nContent-Transfer-Encoding: base64\n\n{}\n--x--",
        "cid:p ".repeat(9000),
        "A".repeat(90_000),
    );
    assert!(matches!(mail(&picture), Err(Error::LimitExceeded(_))));
    let cut = HTML.windows(9).position(|w| w == b"Vers=C3=A").unwrap();
    assert!(decode(&HTML[..cut]).is_ok());
}
