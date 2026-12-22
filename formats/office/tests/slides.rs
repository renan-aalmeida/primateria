//! Slides: `pptx-pandoc.pptx` is pandoc 3.4's of `pptx-pandoc.md`, and
//! `pptx-libreoffice.pptx` and `odp-libreoffice.odp` are what LibreOffice 24.2
//! saves of it. LibreOffice does not mark the header row of the table.

use primateria_core::{
    Block, Confidence, DecodeContext, Decoder, Error, Inline, Limits, Object, Probe,
};
use primateria_format_office::{
    DocxProbe, OdpDecoder, OdpProbe, OdtDecoder, OdtProbe, PptxDecoder, PptxProbe,
};

const PPTX: &[u8] = include_bytes!("fixtures/pptx-pandoc.pptx");
const PPTX_LIBREOFFICE: &[u8] = include_bytes!("fixtures/pptx-libreoffice.pptx");
const ODP: &[u8] = include_bytes!("fixtures/odp-libreoffice.odp");

fn blocks(decoder: &dyn Decoder, input: &[u8]) -> Vec<Block> {
    match decoder
        .decode(input, &DecodeContext::new(&Limits::default()))
        .unwrap()
    {
        Object::Document(document) => document.blocks,
        other => panic!("{other:?}"),
    }
}

#[test]
fn slides_read_as_a_document() {
    let text = |t: &str| Inline::Text(t.to_owned());
    let title = |t: &str| Block::Heading {
        level: 1,
        content: vec![text(t)],
    };
    let line = |t: &str| vec![Block::Paragraph(vec![text(t)])];
    let row = |cells: [&str; 3]| cells.map(|cell| vec![text(cell)]).to_vec();
    let mut expected = vec![
        title("Oficina de março"),
        Block::Paragraph(vec![Inline::HardBreak, Inline::HardBreak, text("Equipe")]),
        title("Orçamento"),
        title("Custos"),
        Block::List {
            start: None,
            tight: true,
            items: vec![
                vec![Block::Paragraph(vec![
                    text("Tinta e "),
                    Inline::Strong(vec![text("pregos")]),
                ])],
                vec![
                    Block::Paragraph(vec![
                        text("Fios, com "),
                        Inline::Emphasis(vec![text("desconto")]),
                    ]),
                    Block::List {
                        start: None,
                        tight: true,
                        items: vec![line("rolo de 100 m"), line("emendas")],
                    },
                ],
                vec![Block::Paragraph(vec![Inline::Link {
                    url: "https://example.org/loja".into(),
                    title: String::new(),
                    content: vec![text("Fornecedor")],
                }])],
            ],
        },
        title("Passos"),
        Block::List {
            start: Some(1),
            tight: true,
            items: vec![
                line("Medir a sala"),
                line("Pintar a parede"),
                line("Refazer a instalação"),
            ],
        },
        title("Tabela"),
        Block::Table {
            header: true,
            rows: vec![
                row(["Item", "Quantidade", "Preço"]),
                row(["Tinta", "12", "R$ 840,00"]),
                row(["Pregos", "500", "R$ 95,90"]),
            ],
        },
        title("Código"),
        Block::Code {
            info: String::new(),
            text: "let total = 12 * 70;".into(),
        },
        Block::Paragraph(vec![
            text("Texto depois — com “aspas” e "),
            Inline::Code("código".into()),
            text("."),
        ]),
    ];
    assert_eq!(blocks(&PptxDecoder, PPTX), expected);
    let Some(Block::Table { header, .. }) = expected.get_mut(8) else {
        panic!()
    };
    *header = false;
    assert_eq!(blocks(&PptxDecoder, PPTX_LIBREOFFICE), expected);
    assert_eq!(blocks(&OdpDecoder, ODP), expected);
}

#[test]
fn refusals_and_probes() {
    assert_eq!(PptxProbe.probe(PPTX), Confidence::Certain);
    assert_eq!(PptxProbe.probe(ODP), Confidence::No);
    assert_eq!(DocxProbe.probe(PPTX), Confidence::No);
    assert_eq!(OdpProbe.probe(ODP), Confidence::Certain);
    assert_eq!(OdtProbe.probe(ODP), Confidence::No);
    for (decoder, input) in [
        (&PptxDecoder as &dyn Decoder, ODP),
        (&OdpDecoder, PPTX),
        (&OdtDecoder, PPTX),
    ] {
        let result = decoder.decode(input, &DecodeContext::new(&Limits::default()));
        assert!(matches!(result, Err(Error::Corrupt(_))), "{result:?}");
    }
}
